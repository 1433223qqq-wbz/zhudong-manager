import { useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  CalendarClock,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Clock,
  Copy,
  CreditCard,
  Crown,
  ExternalLink,
  Gauge,
  Gift,
  History,
  KeyRound,
  Layers,
  Loader2,
  Lock,
  MessageCircle,
  QrCode,
  RefreshCw,
  SearchCheck,
  ShieldCheck,
  Sparkles,
  Wallet,
  XCircle,
  Zap,
} from "lucide-react";
import { toast } from "@/lib/toast";
import { settingsApi } from "@/lib/api/settings";
import {
  formatCny,
  getAuthModeLabel,
  getSessionBalanceCny,
  isAccountAuthMode,
  isJwtAuthMode,
  parseZhudongError,
  zhudongApi,
  type Sub2PaymentOrderResult,
  type Sub2PlanItem,
  type Sub2SubscriptionWindowProgress,
  type ZhudongKeyBilling,
  type ZhudongToken,
} from "@/lib/api/zhudong";
import {
  buildZhudongSiteUrl,
  isSafeQrImageSource,
  isSafeZhudongPaymentUrl,
  ZHUDONG_QQ_GROUP,
  ZHUDONG_SITE_ORIGIN,
  ZHUDONG_SITE_PATHS,
} from "@/config/zhudongCatalog";
import {
  useZhudongBalancePaySubscription,
  useZhudongBoosts,
  useZhudongCancelPaymentOrder,
  useZhudongCreatePaymentOrder,
  useZhudongPaymentConfig,
  useZhudongPlans,
  useZhudongProbeApiKey,
  useZhudongQuickKeyBilling,
  useZhudongRedeemCode,
  useZhudongRedeemHistory,
  useZhudongRefreshProfile,
  useZhudongSession,
  useZhudongSiteStatus,
  useZhudongSubscriptions,
  useZhudongTokens,
  useZhudongVerifyPaymentOrder,
  zhudongKeys,
} from "@/hooks/useZhudong";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { copyText } from "@/lib/clipboard";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";

interface WalletAndBillingViewProps {
  onOpenLogin: () => void;
}

const DEFAULT_RECHARGE_PRESETS = [10, 30, 50, 100, 200] as const;
const PAYMENT_POLL_INTERVAL_MS = 4_000;
const PAYMENT_POLL_TIMEOUT_MS = 15 * 60 * 1000;

function isTokenActiveAndUsable(token: ZhudongToken, nowMs: number): boolean {
  const statusOk =
    token.status === 1 || token.statusText.toLowerCase() === "active";
  if (!statusOk) return false;
  if (token.expiresAt) {
    const expMs = Date.parse(token.expiresAt);
    if (Number.isFinite(expMs) && expMs <= nowMs) return false;
  } else if (token.expiredTime > 0 && token.expiredTime * 1000 <= nowMs) {
    return false;
  }
  if (token.id > 0 && !token.unlimitedQuota && token.remainCny <= 0) {
    return false;
  }
  return true;
}

function formatIsoTime(iso: string | null | undefined): string {
  if (!iso) return "—";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return iso;
  return new Date(ms).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function formatCountdown(
  expiresAt: string | null | undefined,
  nowMs: number,
): { text: string; expired: boolean } {
  if (!expiresAt) return { text: "生效中", expired: false };
  const expMs = Date.parse(expiresAt);
  if (!Number.isFinite(expMs)) return { text: expiresAt, expired: false };
  const diffSec = Math.floor((expMs - nowMs) / 1000);
  if (diffSec <= 0) return { text: "已到期", expired: true };
  const days = Math.floor(diffSec / 86400);
  const hours = Math.floor((diffSec % 86400) / 3600);
  const mins = Math.floor((diffSec % 3600) / 60);
  const secs = diffSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  if (days > 0) {
    return {
      text: `${days}天 ${pad(hours)}:${pad(mins)}:${pad(secs)}`,
      expired: false,
    };
  }
  return {
    text: `${pad(hours)}:${pad(mins)}:${pad(secs)}`,
    expired: false,
  };
}

function normalizeOrderStatus(status: string | null | undefined): string {
  return (status ?? "").trim().toUpperCase();
}

function isOrderCompleted(status: string | null | undefined): boolean {
  const s = normalizeOrderStatus(status);
  return s === "COMPLETED" || s === "PAID" || s === "SUCCESS";
}

function isOrderTerminalFailure(status: string | null | undefined): boolean {
  const s = normalizeOrderStatus(status);
  return (
    s === "CANCELLED" ||
    s === "CANCELED" ||
    s === "EXPIRED" ||
    s === "FAILED" ||
    s === "CLOSED"
  );
}

function getOrderStatusLabel(status: string | null | undefined): string {
  const s = normalizeOrderStatus(status);
  switch (s) {
    case "COMPLETED":
    case "PAID":
    case "SUCCESS":
      return "支付成功";
    case "PENDING":
    case "UNPAID":
    case "CREATED":
    case "PROCESSING":
      return "等待支付";
    case "EXPIRED":
      return "订单已超时";
    case "CANCELLED":
    case "CANCELED":
      return "已取消";
    case "FAILED":
      return "支付失败";
    default:
      return status || "待支付";
  }
}

function getPaymentMethodLabel(type: string, name?: string): string {
  if (name?.trim()) return name.trim();
  const lower = type.trim().toLowerCase();
  if (lower.includes("alipay")) return "支付宝";
  if (lower.includes("wx") || lower.includes("wechat")) return "微信支付";
  return type || "在线支付";
}

function isRenderableQrImage(qrCode: string | null | undefined): boolean {
  return isSafeQrImageSource(qrCode);
}

function formatBalancePayError(error: unknown): {
  title: string;
  description: string;
  requiresJwt?: boolean;
} {
  const parsed = parseZhudongError(error);
  switch (parsed.code) {
    case "SUBSCRIPTION_GROUP_CONFLICT":
      return {
        title: "订阅分组冲突",
        description:
          parsed.message ||
          "当前分组已存在冲突的生效套餐，无法重复或跨档位直购，请先前往官网订阅管理查看。",
      };
    case "SUBSCRIPTION_ALREADY_ACTIVE":
      return {
        title: "套餐已在生效中",
        description:
          parsed.message || "您已激活同款订阅套餐，无需重复使用余额直购。",
      };
    case "USER_INFLIGHT_REQUESTS_ACTIVE":
      return {
        title: "存在进行中的 API 请求",
        description:
          parsed.message ||
          "检测到账户当前有未完成的推理请求，请等待数秒请求结束后再发起余额直购。",
      };
    case "USER_UNSETTLED_BILLING":
      return {
        title: "账单尚未结算完成",
        description:
          parsed.message ||
          "账户存在待结算的消费记录，请稍候数秒刷新余额后再试。",
      };
    case "SUBSCRIPTION_SUSPENDED":
      return {
        title: "订阅已被暂停",
        description:
          parsed.message ||
          "当前分组订阅处于暂停状态，无法直购或续费，请联系官方群客服处理。",
      };
    case "BALANCE_PAY_NOT_ALLOWED":
      return {
        title: "暂不支持余额直购",
        description:
          parsed.message ||
          "当前套餐或账户暂不支持余额直购，请改用在线支付或前往官网购买页。",
      };
    case "PERSONAL_API_KEY_FORBIDDEN":
      return {
        title: "需使用账密登录（JWT）",
        description:
          "个人接口密钥（uak_）无法执行余额扣款与购买操作，请切换为账密登录后再试。",
        requiresJwt: true,
      };
    case "UNAUTHORIZED":
    case "TOKEN_REVOKED":
    case "SESSION_BINDING_MISMATCH":
      return {
        title: "登录状态已失效",
        description:
          parsed.message ||
          "登录会话已过期或被重置，请重新使用账密登录后再试。",
        requiresJwt: true,
      };
    case "INSUFFICIENT_BALANCE":
    case "INSUFFICIENT_QUOTA":
      return {
        title: "账户余额不足",
        description:
          parsed.message ||
          "可用余额不足以购买此套餐，请先在线充值或核销卡密。",
      };
    case "RATE_LIMITED":
      return {
        title: "操作过于频繁",
        description:
          parsed.message || "请求触发服务端限流保护，请稍候数秒再试。",
      };
    case "UPSTREAM_ERROR":
      return {
        title: "服务网关临时波动",
        description:
          parsed.message || "上游服务暂时不可用，未扣款前请稍后重试。",
      };
    default:
      return {
        title: "余额直购失败",
        description:
          parsed.message || extractErrorMessage(error) || "请稍后重试",
      };
  }
}

function getRedeemTypeLabel(redeemType: string): string {
  const lower = redeemType.trim().toLowerCase();
  if (lower.includes("boost") || lower.includes("concurrency")) {
    return "并发卡";
  }
  if (lower.includes("sub")) return "订阅卡";
  if (lower.includes("balance") || lower.includes("credit") || !lower) {
    return "余额充值";
  }
  return redeemType;
}

function SubscriptionProgressBar({
  label,
  progress,
}: {
  label: string;
  progress: Sub2SubscriptionWindowProgress;
}) {
  const pct = Math.max(
    0,
    Math.min(100, Number.isFinite(progress.percent) ? progress.percent : 0),
  );
  const toneClass =
    pct >= 90 ? "bg-danger" : pct >= 75 ? "bg-warning" : "bg-action";
  return (
    <div className="space-y-1">
      <div className="flex items-center justify-between gap-2 text-[11.5px]">
        <span className="font-medium text-fg-2">{label}</span>
        <span className="font-mono tabular-nums text-fg-1">
          {formatCny(progress.usedCny, 2)}
          {progress.limitCny != null && progress.limitCny > 0
            ? ` / ${formatCny(progress.limitCny, 2)}`
            : "（不限）"}
          <span className="ms-1.5 text-fg-3">({pct.toFixed(0)}%)</span>
        </span>
      </div>
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-subtle">
        <div
          className={cn(
            "h-full rounded-full transition-[width] duration-300",
            toneClass,
          )}
          style={{ width: `${pct}%` }}
        />
      </div>
      <div className="flex items-center justify-between text-[10.5px] text-fg-3">
        <span>
          {progress.remainingCny != null
            ? `剩余 ${formatCny(progress.remainingCny, 2)}`
            : "周期额度可用"}
        </span>
        {progress.resetsAt && (
          <span>重置：{formatIsoTime(progress.resetsAt)}</span>
        )}
      </div>
    </div>
  );
}

export function WalletAndBillingView({
  onOpenLogin,
}: WalletAndBillingViewProps) {
  const queryClient = useQueryClient();
  const sessionQuery = useZhudongSession();
  const session = sessionQuery.data;

  const isAuthenticated = Boolean(session?.authenticated);
  const isAccountLoggedIn =
    isAuthenticated && isAccountAuthMode(session?.authMode);
  const isJwt = isAuthenticated && isJwtAuthMode(session?.authMode);
  const isApiKeyMode = isAuthenticated && session?.authMode === "api_key";

  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const siteStatusQuery = useZhudongSiteStatus(activeBaseUrl, true);
  const liveSiteStatus = siteStatusQuery.data?.status;
  const publicSettings = liveSiteStatus?.publicSettings ?? null;

  const purchaseUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.purchase,
  );
  const keysUrl = buildZhudongSiteUrl(activeBaseUrl, ZHUDONG_SITE_PATHS.keys);
  const subscriptionsUrl = buildZhudongSiteUrl(
    activeBaseUrl,
    ZHUDONG_SITE_PATHS.subscriptions,
  );
  const qqGroup = liveSiteStatus?.qqGroup?.trim() || ZHUDONG_QQ_GROUP;
  const paymentEnabledBySite =
    publicSettings?.paymentEnabled ??
    liveSiteStatus?.enableOnlineTopup !== false;

  const tokensQuery = useZhudongTokens({
    page: 1,
    size: 100,
    enabled: isAuthenticated,
  });
  const quickKeyBillingQuery = useZhudongQuickKeyBilling(isApiKeyMode);
  const boostsQuery = useZhudongBoosts(isAccountLoggedIn);
  const subscriptionsQuery = useZhudongSubscriptions(isAccountLoggedIn);
  const plansQuery = useZhudongPlans(isAccountLoggedIn);
  const paymentConfigQuery = useZhudongPaymentConfig(isJwt);

  const [redeemHistoryPage, setRedeemHistoryPage] = useState(1);
  const redeemHistoryQuery = useZhudongRedeemHistory({
    page: redeemHistoryPage,
    pageSize: 5,
    enabled: isAccountLoggedIn,
  });

  const refreshMutation = useZhudongRefreshProfile();
  const redeemMutation = useZhudongRedeemCode();
  const probeMutation = useZhudongProbeApiKey();
  const balancePayMutation = useZhudongBalancePaySubscription();
  const createOrderMutation = useZhudongCreatePaymentOrder();
  const verifyOrderMutation = useZhudongVerifyPaymentOrder();
  const cancelOrderMutation = useZhudongCancelPaymentOrder();

  const [planTab, setPlanTab] = useState<"all" | "subscription" | "boost">(
    "all",
  );
  const [confirmPlan, setConfirmPlan] = useState<Sub2PlanItem | null>(null);
  const [rechargeAmount, setRechargeAmount] = useState("50");
  const [selectedPaymentType, setSelectedPaymentType] = useState("");
  const [activeOrder, setActiveOrder] = useState<Sub2PaymentOrderResult | null>(
    null,
  );
  const [activeOrderTitle, setActiveOrderTitle] = useState("账户余额充值");
  const [orderPollTimedOut, setOrderPollTimedOut] = useState(false);

  const [redeemKey, setRedeemKey] = useState("");
  const [probeKeyInput, setProbeKeyInput] = useState("");
  const [probeResult, setProbeResult] = useState<ZhudongKeyBilling | null>(
    null,
  );
  const [nowMs, setNowMs] = useState(() => Date.now());

  const mountedRef = useRef(true);
  const redeemingRef = useRef(false);
  const probingRef = useRef(false);
  const probeRunIdRef = useRef(0);
  const balancePayingRef = useRef(false);
  const creatingOrderRef = useRef(false);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  // Reset per-account sensitive inputs & ephemeral UI state whenever user / auth mode changes
  useEffect(() => {
    probeRunIdRef.current += 1;
    probingRef.current = false;
    setProbeKeyInput("");
    setRedeemKey("");
    setProbeResult(null);
    setConfirmPlan(null);
    setActiveOrder(null);
    setOrderPollTimedOut(false);
    setRedeemHistoryPage(1);
  }, [
    session?.authenticated,
    session?.authMode,
    session?.user?.id,
    session?.quickApiKeyMasked,
  ]);

  // Refresh reference clock whenever boosts data changes so newly purchased boosts show accurate countdown immediately
  useEffect(() => {
    if (boostsQuery.data) {
      setNowMs(Date.now());
    }
  }, [boostsQuery.data]);

  // Tick every second while active boost cards exist so countdown updates live
  const hasActiveBoosts = Boolean(
    boostsQuery.data?.boosts.some(
      (b) =>
        b.expiresAt &&
        Number.isFinite(Date.parse(b.expiresAt)) &&
        Date.parse(b.expiresAt) > nowMs,
    ),
  );
  useEffect(() => {
    if (!hasActiveBoosts) return;
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1_000);
    return () => window.clearInterval(id);
  }, [hasActiveBoosts]);

  // Default payment method selection once paymentConfig loads
  const enabledPaymentMethods = useMemo(
    () => (paymentConfigQuery.data?.methods ?? []).filter((m) => m.enabled),
    [paymentConfigQuery.data?.methods],
  );
  useEffect(() => {
    if (enabledPaymentMethods.length === 0) return;
    if (
      !selectedPaymentType ||
      !enabledPaymentMethods.some((m) => m.type === selectedPaymentType)
    ) {
      setSelectedPaymentType(enabledPaymentMethods[0].type);
    }
  }, [enabledPaymentMethods, selectedPaymentType]);

  // Poll pending payment order every 4s until COMPLETED / terminal / timeout
  const activeOrderId = activeOrder?.orderId ?? null;
  const activeOrderStatus = activeOrder?.status;
  const activeOrderExpiresAt = activeOrder?.expiresAt ?? null;
  const shouldPollOrder =
    activeOrderId !== null &&
    !isOrderCompleted(activeOrderStatus) &&
    !isOrderTerminalFailure(activeOrderStatus) &&
    !orderPollTimedOut;

  useEffect(() => {
    if (!shouldPollOrder || activeOrderId === null) return;
    const startedAt = Date.now();
    const expireDeadlineMs = activeOrderExpiresAt
      ? Date.parse(activeOrderExpiresAt)
      : Number.NaN;
    const deadlineMs = Number.isFinite(expireDeadlineMs)
      ? Math.min(expireDeadlineMs, startedAt + PAYMENT_POLL_TIMEOUT_MS)
      : startedAt + PAYMENT_POLL_TIMEOUT_MS;

    let stopped = false;
    let inFlight = false;

    const pollOnce = async () => {
      if (stopped || inFlight) return;
      if (Date.now() >= deadlineMs) {
        if (mountedRef.current) {
          setOrderPollTimedOut(true);
        }
        return;
      }
      inFlight = true;
      try {
        const latest = await zhudongApi.getPaymentOrder(activeOrderId);
        if (!mountedRef.current || stopped) return;
        setActiveOrder(latest);
        if (isOrderCompleted(latest.status)) {
          toast.success("支付已到账，正在同步账户余额与套餐状态");
          void queryClient.invalidateQueries({ queryKey: zhudongKeys.session });
          void queryClient.invalidateQueries({
            queryKey: zhudongKeys.subscriptions,
          });
          void queryClient.invalidateQueries({ queryKey: zhudongKeys.boosts });
          void queryClient.invalidateQueries({ queryKey: zhudongKeys.plans });
          void queryClient.invalidateQueries({
            queryKey: zhudongKeys.availableGroups,
          });
          void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
          void queryClient.invalidateQueries({
            queryKey: zhudongKeys.modelPlaza,
          });
          void queryClient.invalidateQueries({
            queryKey: zhudongKeys.paymentOrdersRoot,
          });
          void refreshMutation.mutateAsync().catch(() => undefined);
        } else if (isOrderTerminalFailure(latest.status)) {
          toast.warning(`订单状态：${getOrderStatusLabel(latest.status)}`);
        }
      } catch {
        // Keep polling transiently until timeout; user can also click manual verify
      } finally {
        inFlight = false;
      }
    };

    const timer = window.setInterval(() => {
      void pollOnce();
    }, PAYMENT_POLL_INTERVAL_MS);

    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shouldPollOrder, activeOrderId, activeOrderExpiresAt]);

  const quickKeyBilling = isApiKeyMode ? quickKeyBillingQuery.data : undefined;
  const quickKeyAccount = quickKeyBilling?.accountKey ?? null;
  const quickKeyInvalid =
    isApiKeyMode &&
    !quickKeyBillingQuery.isLoading &&
    Boolean(quickKeyBilling) &&
    quickKeyBilling?.valid === false &&
    !quickKeyBilling.networkError;
  const quickKeyBillingOffline =
    isApiKeyMode &&
    !quickKeyBillingQuery.isLoading &&
    !quickKeyInvalid &&
    (quickKeyBillingQuery.isError ||
      !quickKeyBilling ||
      Boolean(quickKeyBilling.networkError));

  const balanceCny = getSessionBalanceCny(session);
  const usedCny = session?.user
    ? Number.isFinite(session.user.usedQuotaCny)
      ? session.user.usedQuotaCny
      : null
    : isApiKeyMode && quickKeyAccount
      ? quickKeyAccount.quotaUsedCny
      : isApiKeyMode &&
          quickKeyBilling &&
          !quickKeyBilling.networkError &&
          quickKeyBilling.valid &&
          quickKeyBilling.billingAvailable !== false
        ? quickKeyBilling.usedUsd
        : null;

  const heroBalanceLabel =
    balanceCny !== null
      ? formatCny(balanceCny, 2)
      : isApiKeyMode
        ? quickKeyBillingQuery.isLoading
          ? "检测中..."
          : quickKeyInvalid
            ? quickKeyAccount?.unusableCause
              ? `密钥不可用 (${quickKeyAccount.unusableCause})`
              : "密钥不可用"
            : quickKeyBillingOffline
              ? "离线/待探测"
              : quickKeyAccount
                ? !quickKeyAccount.quotaLimited
                  ? quickKeyBilling?.accountBalanceCny != null
                    ? formatCny(quickKeyBilling.accountBalanceCny, 2)
                    : "不限额度"
                  : formatCny(quickKeyAccount.quotaRemainingCny, 2)
                : quickKeyBilling?.billingAvailable === false
                  ? "待联网检测"
                  : quickKeyBilling?.unlimitedQuota ||
                      (quickKeyBilling &&
                        quickKeyBilling.billingAvailable &&
                        quickKeyBilling.hardLimitUsd >= 100_000_000)
                    ? "不限额度"
                    : quickKeyBilling
                      ? formatCny(quickKeyBilling.remainingUsd, 2)
                      : "离线/待探测"
        : "¥ —";

  const heroBalanceTitle =
    quickKeyInvalid ||
    quickKeyBillingOffline ||
    quickKeyBilling?.billingAvailable === false
      ? quickKeyBilling?.message ||
        "暂未获取到密钥实时额度，可点击右上角刷新重试"
      : undefined;

  const activeTokensCount = useMemo(() => {
    if (!tokensQuery.data) return null;
    const now = Date.now();
    return tokensQuery.data.items.filter((t) => isTokenActiveAndUsable(t, now))
      .length;
  }, [tokensQuery.data]);

  const plans = useMemo(
    () =>
      (plansQuery.data ?? []).filter((p) => {
        const st = p.status?.trim().toLowerCase();
        if (!st) return true;
        return (
          st !== "inactive" &&
          st !== "disabled" &&
          st !== "deleted" &&
          st !== "archived" &&
          st !== "delisted"
        );
      }),
    [plansQuery.data],
  );
  const filteredPlans = useMemo(() => {
    if (planTab === "boost") return plans.filter((p) => p.isBoost);
    if (planTab === "subscription") return plans.filter((p) => !p.isBoost);
    return plans;
  }, [plans, planTab]);
  const boostPlanCount = useMemo(
    () => plans.filter((p) => p.isBoost).length,
    [plans],
  );
  const subPlanCount = plans.length - boostPlanCount;

  const boosts = boostsQuery.data;
  const activeBoostItems = useMemo(
    () =>
      (boosts?.boosts ?? []).filter((b) => {
        const st = b.status.trim().toLowerCase();
        if (st === "expired" || st === "cancelled" || st === "inactive") {
          return false;
        }
        return true;
      }),
    [boosts?.boosts],
  );

  const subscriptions = subscriptionsQuery.data;
  const paymentConfig = paymentConfigQuery.data;
  const rechargePresets =
    paymentConfig?.presetAmounts && paymentConfig.presetAmounts.length > 0
      ? paymentConfig.presetAmounts
      : DEFAULT_RECHARGE_PRESETS;

  const handleOpenExternal = async (url: string) => {
    try {
      await settingsApi.openExternal(url);
    } catch (error) {
      toast.error("打开外部链接失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleOpenPaymentUrl = async (payUrl: string) => {
    if (!isSafeZhudongPaymentUrl(payUrl)) {
      toast.error("支付链接安全校验未通过", {
        description: "仅允许打开 HTTPS 协议的安全支付页面。",
      });
      return;
    }
    await handleOpenExternal(payUrl);
  };

  const handleRefresh = async () => {
    try {
      await refreshMutation.mutateAsync();
      const tasks: Promise<unknown>[] = [
        siteStatusQuery.refetch(),
        tokensQuery.refetch(),
      ];
      if (isAccountLoggedIn) {
        tasks.push(
          boostsQuery.refetch(),
          subscriptionsQuery.refetch(),
          plansQuery.refetch(),
          redeemHistoryQuery.refetch(),
        );
        if (isJwt) {
          tasks.push(paymentConfigQuery.refetch());
        }
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.availableGroups,
        });
        void queryClient.invalidateQueries({ queryKey: zhudongKeys.pricing });
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.modelPlaza,
        });
      } else if (isApiKeyMode) {
        tasks.push(quickKeyBillingQuery.refetch());
      }
      await Promise.allSettled(tasks);
      if (!mountedRef.current) return;
      toast.success("账户余额、并发与订阅状态已同步");
    } catch (error) {
      if (!mountedRef.current) return;
      toast.error("同步账户信息失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleConfirmBalancePay = async () => {
    if (!confirmPlan || balancePayingRef.current) return;
    if (!isJwt) {
      toast.info("余额直购需使用账密登录（JWT），请先切换登录方式");
      setConfirmPlan(null);
      onOpenLogin();
      return;
    }
    const targetPlan = confirmPlan;
    const runId = probeRunIdRef.current;
    balancePayingRef.current = true;
    try {
      const result = await balancePayMutation.mutateAsync(targetPlan.id);
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      toast.success(
        result.isBoost
          ? `已成功购买并发加速卡「${result.planName || targetPlan.name}」`
          : `已成功开通套餐「${result.planName || targetPlan.name}」`,
        {
          description: `实付 ${formatCny(result.price, 2)}，当前余额 ${formatCny(result.newBalance, 2)}`,
        },
      );
      setConfirmPlan(null);
      void refreshMutation.mutateAsync().catch(() => undefined);
    } catch (error) {
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      const mapped = formatBalancePayError(error);
      toast.error(mapped.title, {
        description: mapped.description,
      });
      if (mapped.requiresJwt) {
        setConfirmPlan(null);
        onOpenLogin();
      }
    } finally {
      balancePayingRef.current = false;
    }
  };

  const handleCreateBalanceOrder = async (event: React.FormEvent) => {
    event.preventDefault();
    if (creatingOrderRef.current || createOrderMutation.isPending) return;
    if (!isJwt) {
      toast.info("客户端内发起易支付订单需先使用账密登录（JWT）");
      onOpenLogin();
      return;
    }
    const amount = Number.parseFloat(rechargeAmount.trim());
    if (!Number.isFinite(amount) || amount <= 0) {
      toast.error("请输入有效的充值金额（元）");
      return;
    }
    const minAmt = paymentConfig?.minAmount ?? 1;
    const maxAmt = paymentConfig?.maxAmount ?? 100_000;
    if (minAmt > 0 && amount < minAmt) {
      toast.error(`单笔充值金额不能低于 ${formatCny(minAmt, 2)}`);
      return;
    }
    if (maxAmt > 0 && amount > maxAmt) {
      toast.error(`单笔充值金额不能超过 ${formatCny(maxAmt, 2)}`);
      return;
    }
    const paymentType =
      selectedPaymentType || enabledPaymentMethods[0]?.type || "alipay";

    const runId = probeRunIdRef.current;
    creatingOrderRef.current = true;
    try {
      const order = await createOrderMutation.mutateAsync({
        orderType: "balance",
        amount,
        paymentType,
        isMobile: false,
      });
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      setOrderPollTimedOut(false);
      setActiveOrderTitle(`账户余额充值 ${formatCny(order.amount, 2)}`);
      setActiveOrder(order);
      if (order.payUrl && !order.qrCode) {
        void handleOpenPaymentUrl(order.payUrl);
      }
    } catch (error) {
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      const parsed = parseZhudongError(error);
      if (
        parsed.code === "PERSONAL_API_KEY_FORBIDDEN" ||
        parsed.code === "UNAUTHORIZED" ||
        parsed.code === "TOKEN_REVOKED" ||
        parsed.code === "SESSION_BINDING_MISMATCH"
      ) {
        toast.warning("发起支付订单需使用有效的账密登录（JWT）", {
          description:
            parsed.message ||
            "个人接口密钥（uak_）或过期会话不支持创建支付订单。",
        });
        onOpenLogin();
      } else {
        toast.error("创建支付订单失败", {
          description:
            parsed.message || extractErrorMessage(error) || undefined,
        });
      }
    } finally {
      creatingOrderRef.current = false;
    }
  };

  const handleCreatePlanPaymentOrder = async (plan: Sub2PlanItem) => {
    if (creatingOrderRef.current || createOrderMutation.isPending) return;
    if (!isJwt) {
      toast.info("客户端内发起套餐在线支付需先使用账密登录（JWT）");
      onOpenLogin();
      return;
    }
    const paymentType =
      selectedPaymentType || enabledPaymentMethods[0]?.type || "alipay";
    const runId = probeRunIdRef.current;
    creatingOrderRef.current = true;
    try {
      const order = await createOrderMutation.mutateAsync({
        orderType: "subscription",
        planId: plan.id,
        paymentType,
        isMobile: false,
      });
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      setOrderPollTimedOut(false);
      setActiveOrderTitle(`购买「${plan.name}」`);
      setActiveOrder(order);
      if (order.payUrl && !order.qrCode) {
        void handleOpenPaymentUrl(order.payUrl);
      }
    } catch (error) {
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      const parsed = parseZhudongError(error);
      toast.error("创建套餐支付订单失败", {
        description: parsed.message || extractErrorMessage(error) || undefined,
      });
    } finally {
      creatingOrderRef.current = false;
    }
  };

  const handleManualVerifyOrder = async () => {
    if (!activeOrder || verifyOrderMutation.isPending) return;
    const runId = probeRunIdRef.current;
    const targetOrderId = activeOrder.orderId;
    try {
      const latest = await verifyOrderMutation.mutateAsync(
        activeOrder.outTradeNo,
      );
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      setActiveOrder((current) =>
        current && current.orderId === targetOrderId ? latest : current,
      );
      if (isOrderCompleted(latest.status)) {
        toast.success("核验通过，支付已到账");
        void refreshMutation.mutateAsync().catch(() => undefined);
      } else if (isOrderTerminalFailure(latest.status)) {
        toast.warning(`订单状态：${getOrderStatusLabel(latest.status)}`);
      } else {
        toast.info("暂未检测到支付回调，请完成扫码支付后稍候重试");
      }
    } catch (error) {
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      toast.error("手动核验订单失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleCancelActiveOrder = async () => {
    if (!activeOrder || cancelOrderMutation.isPending) return;
    const runId = probeRunIdRef.current;
    const targetOrderId = activeOrder.orderId;
    try {
      await cancelOrderMutation.mutateAsync(targetOrderId);
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      toast.info("已取消该支付订单");
      setActiveOrder((current) =>
        current && current.orderId === targetOrderId ? null : current,
      );
      setOrderPollTimedOut(false);
    } catch (error) {
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      toast.error("取消订单失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleRedeem = async (event: React.FormEvent) => {
    event.preventDefault();
    if (redeemingRef.current) return;
    if (!isJwt) {
      toast.info(
        isAccountLoggedIn
          ? "卡密兑换需使用账密登录（JWT），个人接口密钥（uak_）不支持核销"
          : "请先使用账密登录诛冬账户后再核销兑换码",
      );
      onOpenLogin();
      return;
    }
    const cleaned = redeemKey.trim();
    if (!cleaned) {
      toast.error("请输入兑换码");
      return;
    }
    const runId = probeRunIdRef.current;
    redeemingRef.current = true;
    try {
      const result = await redeemMutation.mutateAsync(cleaned);
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      if (result.success) {
        const addedLabel =
          result.amountCny > 0 ? `到账 ${formatCny(result.amountCny, 2)}` : "";
        const balanceLabel =
          result.newBalance != null
            ? `当前余额 ${formatCny(result.newBalance, 2)}`
            : "";
        const desc = [addedLabel, balanceLabel].filter(Boolean).join("，");
        toast.success(result.message || "兑换码核销成功", {
          description: desc || undefined,
        });
        setRedeemKey("");
        void refreshMutation.mutateAsync().catch(() => undefined);
      } else {
        toast.warning(result.message || "兑换未能完成，请检查兑换码状态");
      }
    } catch (error) {
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      const parsed = parseZhudongError(error);
      if (
        parsed.code === "PERSONAL_API_KEY_FORBIDDEN" ||
        parsed.code === "UNAUTHORIZED" ||
        parsed.code === "TOKEN_REVOKED" ||
        parsed.code === "SESSION_BINDING_MISMATCH"
      ) {
        toast.warning("需使用有效的账密登录（JWT）核销兑换码", {
          description:
            parsed.message ||
            "个人接口密钥（uak_）或过期会话无法调用卡密兑换接口，请重新账密登录。",
        });
        onOpenLogin();
      } else {
        toast.error("兑换码核销失败", {
          description:
            parsed.message || extractErrorMessage(error) || undefined,
        });
      }
    } finally {
      redeemingRef.current = false;
    }
  };

  const handleProbeKey = async (event: React.FormEvent) => {
    event.preventDefault();
    if (probingRef.current) return;
    const cleanedKey = probeKeyInput.trim();
    if (!cleanedKey && !isApiKeyMode) {
      toast.error("请先粘贴要探测的 sk- API Key");
      return;
    }
    const runId = ++probeRunIdRef.current;
    probingRef.current = true;
    try {
      const result = await probeMutation.mutateAsync(cleanedKey || undefined);
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      setProbeResult(result);
      if (!cleanedKey && isApiKeyMode) {
        queryClient.setQueryData(zhudongKeys.quickKeyBilling, result);
        void queryClient.invalidateQueries({
          queryKey: zhudongKeys.tokensRoot,
        });
      }
      if (result.valid) {
        toast.success(
          result.billingAvailable === false
            ? "密钥鉴权通过（实时额度暂未返回）"
            : "密钥有效，已获取实时额度与分组信息",
        );
      } else if (result.httpStatus === 502) {
        toast.warning("上游通道临时异常，与您的密钥无关，请稍后重试");
      } else if (result.networkError) {
        toast.warning(result.message || "网络异常或网关暂不可达，请稍后重试");
      } else {
        toast.warning(result.message || "密钥校验未通过");
      }
    } catch (error) {
      if (!mountedRef.current || probeRunIdRef.current !== runId) return;
      setProbeResult(null);
      toast.error("探测 API Key 失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      if (probeRunIdRef.current === runId) {
        probingRef.current = false;
      }
    }
  };

  const redeemHistory = redeemHistoryQuery.data;
  const redeemTotalPages = redeemHistory
    ? Math.max(1, Math.ceil(redeemHistory.total / redeemHistory.pageSize))
    : 1;

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <AppPageHeader
        icon={<Wallet className="h-5 w-5 text-action-text" strokeWidth={1.7} />}
        title="充值与订阅"
        subtitle={
          <span className="hidden xl:inline">
            人民币余额 / 双通道并发 / 订阅套餐 / 易支付与卡密
          </span>
        }
        actions={
          <div className="flex items-center gap-2">
            {isAuthenticated && (
              <Button
                type="button"
                variant="neutral"
                size="compact"
                disabled={refreshMutation.isPending}
                onClick={() => void handleRefresh()}
              >
                <RefreshCw
                  className={cn(
                    "h-3.5 w-3.5",
                    refreshMutation.isPending && "animate-spin",
                  )}
                />
                刷新资产
              </Button>
            )}
            <Button
              type="button"
              variant="solid"
              size="compact"
              onClick={() => void handleOpenExternal(purchaseUrl)}
            >
              <ExternalLink className="h-3.5 w-3.5" />
              官网购买中心
            </Button>
          </div>
        }
      />

      <div
        id="main-content"
        className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto overflow-x-hidden scroll-stable px-6 pb-10 pt-5"
      >
        <div className="mx-auto flex w-full min-w-0 max-w-[1020px] flex-col gap-5">
          {/* 1. Top Balance Hero */}
          <section className="zd-hero rounded-panel p-6">
            <div className="flex flex-wrap items-center justify-between gap-5">
              <div className="space-y-1.5">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-semibold zd-amber-pill">
                    <Sparkles className="h-3 w-3" />
                    {isAccountLoggedIn
                      ? `当前账户：${session?.user?.displayName || session?.user?.username || "已登录"}`
                      : isApiKeyMode
                        ? `单 Key 极速模式 (${session?.quickApiKeyMasked || "sk-..."})`
                        : "未登录诛冬账户"}
                  </span>
                  {isAuthenticated && (
                    <span className="rounded-full bg-subtle px-2 py-0.5 text-[11px] font-medium text-fg-2">
                      {getAuthModeLabel(session?.authMode)}
                    </span>
                  )}
                </div>

                <div className="flex items-baseline gap-3">
                  <span
                    className={cn(
                      "text-[34px] font-bold leading-none tracking-tight tabular-nums",
                      quickKeyInvalid ? "text-danger-text" : "text-fg-1",
                    )}
                    title={heroBalanceTitle}
                  >
                    {heroBalanceLabel}
                  </span>
                  <span className="text-caption text-fg-2">
                    {isApiKeyMode ? "密钥可用额度 (CNY)" : "可用余额 (CNY)"}
                  </span>
                </div>

                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-caption text-fg-2">
                  {session?.user && (
                    <span>
                      累计充值：
                      <strong className="font-semibold tabular-nums text-fg-1">
                        {formatCny(session.user.totalRecharged, 2)}
                      </strong>
                    </span>
                  )}
                  <span>
                    累计消费：
                    <strong className="font-semibold tabular-nums text-fg-1">
                      {usedCny !== null ? formatCny(usedCny, 2) : "—"}
                    </strong>
                  </span>
                  {isAccountLoggedIn && (
                    <span>
                      生效订阅：
                      <strong className="font-semibold tabular-nums text-fg-1">
                        {subscriptions ? subscriptions.activeCount : "—"}
                      </strong>
                    </span>
                  )}
                  <span>
                    有效密钥：
                    <strong className="font-semibold tabular-nums text-fg-1">
                      {activeTokensCount != null ? activeTokensCount : "—"}
                    </strong>
                  </span>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-2.5">
                <Button
                  type="button"
                  variant="solid"
                  size="regular"
                  onClick={() => void handleOpenExternal(purchaseUrl)}
                >
                  <CreditCard className="h-4 w-4" />
                  前往官网充值 / 买套餐
                  <ExternalLink className="h-3.5 w-3.5 opacity-80" />
                </Button>
                {!isJwt && (
                  <Button
                    type="button"
                    variant="neutral"
                    size="regular"
                    onClick={onOpenLogin}
                  >
                    {isAccountLoggedIn ? "切换账密登录 (JWT)" : "登录完整账户"}
                  </Button>
                )}
                <Button
                  type="button"
                  variant="neutral"
                  size="regular"
                  onClick={() => void handleOpenExternal(keysUrl)}
                >
                  <KeyRound className="h-4 w-4" />
                  官网密钥管理
                </Button>
              </div>
            </div>
          </section>

          {/* 2. Dual-Channel Concurrency Section (Account Modes) */}
          {isAccountLoggedIn && (
            <section className="zd-card space-y-4 rounded-panel p-5">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="flex items-center gap-2.5">
                  <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-action-soft text-action-text">
                    <Gauge className="h-4 w-4" />
                  </span>
                  <div>
                    <h3 className="m-0 text-section text-fg-1">
                      双通道并发配额（严格隔离）
                    </h3>
                    <p className="m-0 text-caption text-fg-2">
                      按量并发通道与订阅套餐独立并发通道彼此严格隔离、互不抢占；生效中的
                      24h 并发加速卡自动叠加至双通道
                    </p>
                  </div>
                </div>
                {boosts && boosts.boostDelta > 0 && (
                  <span className="inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11.5px] font-semibold zd-amber-pill">
                    <Zap className="h-3 w-3" />
                    当前加速卡 +{boosts.boostDelta} 并发
                  </span>
                )}
              </div>

              {boostsQuery.isLoading ? (
                <div className="flex items-center gap-2 py-3 text-caption text-fg-2">
                  <Loader2 className="h-4 w-4 animate-spin text-action-text" />
                  正在获取双通道并发状态...
                </div>
              ) : boostsQuery.isError ? (
                <div className="flex items-center justify-between rounded-control border border-warning/40 bg-warning-soft/60 px-3.5 py-2.5 text-caption text-warning-text">
                  <span>
                    暂未获取到并发通道信息：
                    {extractErrorMessage(boostsQuery.error) || "请稍后重试"}
                  </span>
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    onClick={() => void boostsQuery.refetch()}
                  >
                    重试
                  </Button>
                </div>
              ) : (
                <>
                  <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                    {/* Pay-as-you-go concurrency channel */}
                    <div className="rounded-control border border-border bg-muted/40 p-4">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[13px] font-semibold text-fg-1">
                          按量并发通道
                        </span>
                        <span className="rounded-full bg-subtle px-2 py-0.5 text-[10.5px] font-medium text-fg-2">
                          按量余额分组专用
                        </span>
                      </div>
                      <div className="mt-2 flex items-baseline gap-2">
                        <span className="font-mono text-[26px] font-bold leading-none tabular-nums text-fg-1">
                          {boosts?.effectiveConcurrency ??
                            (boosts?.baseConcurrency ??
                              session?.user?.concurrency ??
                              100) + (boosts?.boostDelta ?? 0)}
                        </span>
                        <span className="text-caption text-fg-3">
                          当前生效并发
                        </span>
                      </div>
                      <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[11.5px] tabular-nums text-fg-2">
                        <span>
                          基础并发{" "}
                          {boosts?.baseConcurrency ??
                            session?.user?.concurrency ??
                            100}
                        </span>
                        <span>+</span>
                        <span
                          className={
                            (boosts?.boostDelta ?? 0) > 0
                              ? "font-semibold text-action-text"
                              : "text-fg-3"
                          }
                        >
                          24h 加速卡 +{boosts?.boostDelta ?? 0}
                        </span>
                      </div>
                    </div>

                    {/* Subscription independent concurrency channel */}
                    <div className="rounded-control border border-border bg-muted/40 p-4">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[13px] font-semibold text-fg-1">
                          订阅套餐独立并发通道
                        </span>
                        <span className="rounded-full bg-action-soft px-2 py-0.5 text-[10.5px] font-medium text-action-text">
                          与按量通道严格隔离
                        </span>
                      </div>
                      {boosts?.subscriptionConcurrency != null ||
                      boosts?.effectiveSubscriptionConcurrency != null ? (
                        <>
                          <div className="mt-2 flex items-baseline gap-2">
                            <span className="font-mono text-[26px] font-bold leading-none tabular-nums text-fg-1">
                              {boosts.effectiveSubscriptionConcurrency ??
                                (boosts.subscriptionConcurrency ?? 0) +
                                  boosts.boostDelta}
                            </span>
                            <span className="text-caption text-fg-3">
                              套餐生效并发
                            </span>
                          </div>
                          <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-[11.5px] tabular-nums text-fg-2">
                            <span>
                              套餐基础 {boosts.subscriptionConcurrency ?? 0}
                            </span>
                            <span>+</span>
                            <span
                              className={
                                boosts.boostDelta > 0
                                  ? "font-semibold text-action-text"
                                  : "text-fg-3"
                              }
                            >
                              24h 加速卡 +{boosts.boostDelta}
                            </span>
                          </div>
                        </>
                      ) : (
                        <div className="mt-2 space-y-1">
                          <div className="text-[14px] font-medium text-fg-2">
                            当前暂无生效的订阅套餐并发
                          </div>
                          <div className="text-[11.5px] text-fg-3">
                            开通下方订阅套餐后将启用独立并发通道，不占用您的按量并发配额
                          </div>
                        </div>
                      )}
                    </div>
                  </div>

                  {/* Active 24h Boost Cards Countdown List */}
                  {activeBoostItems.length > 0 && (
                    <div className="space-y-2 border-t border-border pt-3">
                      <div className="flex items-center gap-1.5 text-caption font-semibold text-fg-1">
                        <Clock className="h-3.5 w-3.5 text-action-text" />
                        生效中的 24h 并发加速卡 ({activeBoostItems.length})
                      </div>
                      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                        {activeBoostItems.map((card) => {
                          const countdown = formatCountdown(
                            card.expiresAt,
                            nowMs,
                          );
                          return (
                            <div
                              key={card.id}
                              className="flex items-center justify-between gap-3 rounded-control border border-[var(--zd-brand-border)] bg-action-soft/50 px-3.5 py-2.5 text-caption"
                            >
                              <div className="min-w-0 space-y-0.5">
                                <div className="flex items-center gap-2 font-semibold text-fg-1">
                                  <span className="font-mono text-action-text">
                                    +{card.amount} 并发
                                  </span>
                                  <span className="rounded bg-surface px-1.5 py-px text-[10.5px] font-medium text-fg-2">
                                    {card.status || "生效中"}
                                  </span>
                                </div>
                                <div className="truncate text-[11px] text-fg-3">
                                  到期：{formatIsoTime(card.expiresAt)}
                                </div>
                              </div>
                              <div
                                className={cn(
                                  "shrink-0 rounded-md px-2 py-1 font-mono text-[12px] font-semibold tabular-nums",
                                  countdown.expired
                                    ? "bg-subtle text-fg-3"
                                    : "bg-surface text-action-text shadow-sm",
                                )}
                              >
                                {countdown.text}
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </>
              )}
            </section>
          )}

          {/* 3. Active Subscriptions & Available Plans / 24h Boost Cards */}
          {isAccountLoggedIn && (
            <section className="zd-card space-y-5 rounded-panel p-5">
              {/* Active Subscriptions */}
              <div className="space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2.5">
                    <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-action-soft text-action-text">
                      <Crown className="h-4 w-4" />
                    </span>
                    <div>
                      <h3 className="m-0 text-section text-fg-1">
                        我的订阅套餐与周期进度
                      </h3>
                      <p className="m-0 text-caption text-fg-2">
                        实时追踪日 / 周 / 月订阅额度进度与剩余有效期
                      </p>
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="quiet"
                    size="compact"
                    onClick={() => void handleOpenExternal(subscriptionsUrl)}
                  >
                    官网订阅详情
                    <ExternalLink className="h-3.5 w-3.5" />
                  </Button>
                </div>

                {subscriptionsQuery.isLoading ? (
                  <div className="flex items-center gap-2 py-2 text-caption text-fg-2">
                    <Loader2 className="h-4 w-4 animate-spin text-action-text" />
                    正在拉取生效订阅...
                  </div>
                ) : subscriptionsQuery.isError ? (
                  <div className="rounded-control border border-warning/40 bg-warning-soft/50 px-3.5 py-2.5 text-caption text-warning-text">
                    拉取订阅状态失败：
                    {extractErrorMessage(subscriptionsQuery.error) ||
                      "请稍后重试"}
                  </div>
                ) : !subscriptions || subscriptions.items.length === 0 ? (
                  <div className="rounded-control border border-dashed border-border bg-muted/30 px-4 py-3 text-caption text-fg-2">
                    当前暂无生效中的订阅套餐，可在下方选择订阅套餐或 24h
                    并发加速卡。
                  </div>
                ) : (
                  <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
                    {subscriptions.items.map((sub) => {
                      const isActiveSub =
                        sub.status.trim().toLowerCase() === "active";
                      return (
                        <div
                          key={sub.id}
                          className="space-y-3 rounded-control border border-[var(--zd-brand-border)] bg-surface p-4"
                        >
                          <div className="flex items-start justify-between gap-2">
                            <div className="min-w-0">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <span className="truncate text-[14px] font-semibold text-fg-1">
                                  {sub.planName || sub.groupName}
                                </span>
                                <span
                                  className={cn(
                                    "rounded-full px-2 py-0.5 text-[10.5px] font-semibold",
                                    isActiveSub
                                      ? "bg-success-soft text-success-text"
                                      : "bg-warning-soft text-warning-text",
                                  )}
                                >
                                  {isActiveSub ? "生效中" : sub.status}
                                </span>
                              </div>
                              <div className="mt-1 flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11.5px] text-fg-2">
                                <span>分组：{sub.groupName}</span>
                                {sub.concurrency != null && (
                                  <span className="font-mono text-action-text">
                                    独立并发 {sub.concurrency}
                                  </span>
                                )}
                              </div>
                            </div>
                            <div className="shrink-0 text-end text-[11.5px] text-fg-2">
                              {sub.daysRemaining != null ? (
                                <div className="font-semibold text-fg-1">
                                  剩余 {sub.daysRemaining} 天
                                </div>
                              ) : null}
                              {sub.expiresAt && (
                                <div className="text-[11px] text-fg-3">
                                  至 {formatIsoTime(sub.expiresAt)}
                                </div>
                              )}
                            </div>
                          </div>

                          <div className="space-y-2.5 border-t border-border pt-2.5">
                            {sub.daily && (
                              <SubscriptionProgressBar
                                label="日额度"
                                progress={sub.daily}
                              />
                            )}
                            {sub.weekly && (
                              <SubscriptionProgressBar
                                label="周额度"
                                progress={sub.weekly}
                              />
                            )}
                            {sub.monthly && (
                              <SubscriptionProgressBar
                                label="月额度"
                                progress={sub.monthly}
                              />
                            )}
                            {!sub.daily && !sub.weekly && !sub.monthly && (
                              <div className="text-[11.5px] text-fg-3">
                                套餐有效期内按分组规则不限周期额度或按官网配置执行
                              </div>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>

              {/* Available Plans & 24h Boost Cards */}
              <div className="space-y-3 border-t border-border pt-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-2">
                    <Layers className="h-4 w-4 text-action-text" />
                    <h4 className="m-0 text-[14px] font-semibold text-fg-1">
                      在售订阅套餐与 24h 并发加速卡
                    </h4>
                  </div>
                  {plans.length > 0 && (
                    <div className="inline-flex items-center gap-1 rounded-[8px] bg-subtle p-[3px] text-[12px]">
                      {(
                        [
                          { key: "all", label: `全部 (${plans.length})` },
                          {
                            key: "subscription",
                            label: `订阅套餐 (${subPlanCount})`,
                          },
                          {
                            key: "boost",
                            label: `24h 并发卡 (${boostPlanCount})`,
                          },
                        ] as const
                      ).map((tab) => (
                        <button
                          key={tab.key}
                          type="button"
                          onClick={() => setPlanTab(tab.key)}
                          className={cn(
                            "rounded-[5px] px-2.5 py-1 font-medium transition-colors",
                            planTab === tab.key
                              ? "bg-surface font-semibold text-fg-1 shadow-sm"
                              : "text-fg-2 hover:text-fg-1",
                          )}
                        >
                          {tab.label}
                        </button>
                      ))}
                    </div>
                  )}
                </div>

                {!isJwt && (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border bg-muted/40 px-3.5 py-2 text-[12px] text-fg-2">
                    <span className="inline-flex items-center gap-1.5">
                      <Lock className="h-3.5 w-3.5 text-action-text" />
                      当前为 {getAuthModeLabel(session?.authMode)}
                      ，仅可浏览套餐；余额直购与易支付下单需使用账密登录（JWT）。
                    </span>
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={onOpenLogin}
                    >
                      切换账密登录
                    </Button>
                  </div>
                )}

                {plansQuery.isLoading ? (
                  <div className="flex items-center gap-2 py-3 text-caption text-fg-2">
                    <Loader2 className="h-4 w-4 animate-spin text-action-text" />
                    正在加载在售套餐与并发加速卡...
                  </div>
                ) : plansQuery.isError ? (
                  <div className="rounded-control border border-warning/40 bg-warning-soft/50 px-3.5 py-2.5 text-caption text-warning-text">
                    加载套餐列表失败：
                    {extractErrorMessage(plansQuery.error) || "请稍后重试"}
                  </div>
                ) : filteredPlans.length === 0 ? (
                  <div className="rounded-control border border-dashed border-border bg-muted/30 px-4 py-4 text-center text-caption text-fg-3">
                    当前分类暂无在售商品，可点击右上角前往官网购买中心查看最新活动。
                  </div>
                ) : (
                  <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
                    {filteredPlans.map((plan) => {
                      const durationLabel =
                        plan.validityHours != null && plan.validityHours > 0
                          ? `${plan.validityHours} 小时`
                          : plan.validityDays > 0
                            ? `${plan.validityDays} 天`
                            : "按周期";
                      const canOnlinePay =
                        isJwt &&
                        paymentEnabledBySite &&
                        enabledPaymentMethods.length > 0;
                      return (
                        <div
                          key={plan.id}
                          className="flex flex-col justify-between gap-3 rounded-control border border-border bg-surface p-4 transition-colors hover:border-[var(--zd-brand-border)]"
                        >
                          <div className="space-y-2">
                            <div className="flex items-start justify-between gap-2">
                              <div className="min-w-0">
                                <div className="text-[14px] font-semibold text-fg-1">
                                  {plan.name}
                                </div>
                                <div className="mt-1 flex flex-wrap items-center gap-1">
                                  <span
                                    className={cn(
                                      "rounded-full px-2 py-px text-[10.5px] font-semibold",
                                      plan.isBoost
                                        ? "zd-amber-pill"
                                        : "bg-action-soft text-action-text",
                                    )}
                                  >
                                    {plan.isBoost
                                      ? `24h 并发卡${plan.boostAmount ? ` +${plan.boostAmount}` : ""}`
                                      : "订阅套餐"}
                                  </span>
                                  <span className="rounded-full bg-subtle px-2 py-px text-[10.5px] text-fg-2">
                                    {durationLabel}
                                  </span>
                                  {plan.groupName && (
                                    <span className="truncate rounded-full bg-subtle px-2 py-px text-[10.5px] text-fg-2">
                                      {plan.groupName}
                                    </span>
                                  )}
                                </div>
                              </div>
                            </div>

                            {plan.description && (
                              <p className="m-0 text-[12px] leading-relaxed text-fg-2">
                                {plan.description}
                              </p>
                            )}

                            <div className="flex flex-wrap gap-x-3 gap-y-1 text-[11.5px] text-fg-3">
                              {plan.concurrency != null &&
                                plan.concurrency > 0 && (
                                  <span>独立并发 {plan.concurrency}</span>
                                )}
                              {plan.dailyLimitCny != null &&
                                plan.dailyLimitCny > 0 && (
                                  <span>
                                    日限 {formatCny(plan.dailyLimitCny, 0)}
                                  </span>
                                )}
                              {plan.weeklyLimitCny != null &&
                                plan.weeklyLimitCny > 0 && (
                                  <span>
                                    周限 {formatCny(plan.weeklyLimitCny, 0)}
                                  </span>
                                )}
                              {plan.monthlyLimitCny != null &&
                                plan.monthlyLimitCny > 0 && (
                                  <span>
                                    月限 {formatCny(plan.monthlyLimitCny, 0)}
                                  </span>
                                )}
                            </div>
                          </div>

                          <div className="space-y-2.5 border-t border-border pt-3">
                            <div className="flex items-baseline gap-2">
                              <span className="font-mono text-[20px] font-bold tabular-nums text-fg-1">
                                {formatCny(plan.price, 2)}
                              </span>
                              {plan.originalPrice != null &&
                                plan.originalPrice > plan.price && (
                                  <span className="font-mono text-[12px] tabular-nums text-fg-3 line-through">
                                    {formatCny(plan.originalPrice, 2)}
                                  </span>
                                )}
                            </div>
                            <div className="flex items-center gap-2">
                              {plan.balancePayEnabled && (
                                <Button
                                  type="button"
                                  variant="solid"
                                  size="compact"
                                  className="flex-1"
                                  disabled={balancePayMutation.isPending}
                                  onClick={() => {
                                    if (!isJwt) {
                                      toast.info(
                                        "余额直购需使用账密登录（JWT）",
                                      );
                                      onOpenLogin();
                                      return;
                                    }
                                    setConfirmPlan(plan);
                                  }}
                                >
                                  <Wallet className="h-3.5 w-3.5" />
                                  余额直购
                                </Button>
                              )}
                              {canOnlinePay ? (
                                <Button
                                  type="button"
                                  variant={
                                    plan.balancePayEnabled ? "neutral" : "solid"
                                  }
                                  size="compact"
                                  className={
                                    plan.balancePayEnabled
                                      ? "shrink-0"
                                      : "flex-1"
                                  }
                                  disabled={createOrderMutation.isPending}
                                  onClick={() =>
                                    void handleCreatePlanPaymentOrder(plan)
                                  }
                                >
                                  <CreditCard className="h-3.5 w-3.5" />
                                  在线买
                                </Button>
                              ) : (
                                !plan.balancePayEnabled && (
                                  <Button
                                    type="button"
                                    variant="neutral"
                                    size="compact"
                                    className="flex-1"
                                    onClick={() =>
                                      void handleOpenExternal(purchaseUrl)
                                    }
                                  >
                                    前往官网购买
                                    <ExternalLink className="h-3.5 w-3.5" />
                                  </Button>
                                )
                              )}
                            </div>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            </section>
          )}

          {/* 4. Online Recharge (EasyPay Alipay/WxPay) + CDK Redeem & History Grid */}
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
            {/* Online Recharge via EasyPay */}
            <section className="zd-card flex flex-col justify-between rounded-panel p-5">
              <div className="space-y-4">
                <div className="flex items-start justify-between gap-2">
                  <div className="flex items-center gap-2.5">
                    <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-action text-action-fg shadow-v7-sm">
                      <CreditCard className="h-4 w-4" />
                    </span>
                    <div>
                      <div className="flex items-center gap-1.5">
                        <h3 className="m-0 text-section text-fg-1">
                          在线余额充值（支付宝 / 微信）
                        </h3>
                        <span
                          className={cn(
                            "rounded-full px-2 py-px text-[10.5px] font-semibold",
                            paymentEnabledBySite
                              ? "zd-amber-pill"
                              : "bg-subtle text-fg-3",
                          )}
                        >
                          {paymentEnabledBySite ? "秒到账" : "暂未开放"}
                        </span>
                      </div>
                      <p className="m-0 mt-0.5 text-caption text-fg-2">
                        1:1 人民币元充值，下单后自动每 4 秒轮询到账状态
                      </p>
                    </div>
                  </div>
                </div>

                {!isJwt ? (
                  <div className="space-y-3 rounded-control border border-[var(--zd-brand-border)] bg-action-soft/60 p-4">
                    <p className="m-0 text-caption leading-relaxed text-fg-2">
                      {isAccountLoggedIn
                        ? `当前处于 ${getAuthModeLabel(session?.authMode)} 模式，客户端内直接创建易支付订单需切换为账密登录（JWT）；您也可以直接前往官网充值页完成支付。`
                        : "使用账密登录（JWT）后可直接在客户端内发起支付宝 / 微信充值订单，或点击下方直接打开官网充值页。"}
                    </p>
                    <div className="flex flex-wrap items-center gap-2">
                      <Button
                        type="button"
                        variant="solid"
                        size="regular"
                        onClick={onOpenLogin}
                      >
                        {isAccountLoggedIn
                          ? "切换账密登录 (JWT)"
                          : "立即账密登录"}
                      </Button>
                      <Button
                        type="button"
                        variant="neutral"
                        size="regular"
                        onClick={() => void handleOpenExternal(purchaseUrl)}
                      >
                        <ExternalLink className="h-3.5 w-3.5" />
                        前往官网充值
                      </Button>
                    </div>
                  </div>
                ) : paymentConfigQuery.isLoading ? (
                  <div className="flex items-center gap-2 py-4 text-caption text-fg-2">
                    <Loader2 className="h-4 w-4 animate-spin text-action-text" />
                    正在加载支付通道配置...
                  </div>
                ) : !paymentEnabledBySite ||
                  (paymentConfig && !paymentConfig.enabled) ||
                  enabledPaymentMethods.length === 0 ? (
                  <div className="space-y-3 rounded-control border border-border bg-muted/40 p-4">
                    <p className="m-0 text-caption text-fg-2">
                      {paymentConfigQuery.isError
                        ? `获取支付配置失败（${extractErrorMessage(paymentConfigQuery.error) || "请稍后重试"}），可直接前往官网完成在线充值。`
                        : "站点当前未返回可用的客户端内支付通道，请前往官网充值页或使用右侧卡密兑换。"}
                    </p>
                    <Button
                      type="button"
                      variant="solid"
                      size="regular"
                      className="w-full"
                      onClick={() => void handleOpenExternal(purchaseUrl)}
                    >
                      <ExternalLink className="h-4 w-4" />
                      前往官网充值页 ({activeBaseUrl}/purchase)
                    </Button>
                  </div>
                ) : (
                  <form
                    onSubmit={(e) => void handleCreateBalanceOrder(e)}
                    className="space-y-3.5"
                  >
                    {/* Amount Presets */}
                    <div className="space-y-1.5">
                      <div className="flex items-center justify-between text-caption text-fg-2">
                        <span>选择或输入充值金额（人民币 ¥）</span>
                        {paymentConfig && (
                          <span className="font-mono text-[11px] text-fg-3">
                            范围 ¥{paymentConfig.minAmount} ~ ¥
                            {paymentConfig.maxAmount}
                          </span>
                        )}
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        {rechargePresets.map((preset) => {
                          const active =
                            Number.parseFloat(rechargeAmount) === preset;
                          return (
                            <button
                              key={preset}
                              type="button"
                              onClick={() => setRechargeAmount(String(preset))}
                              className={cn(
                                "rounded-control border px-3 py-1.5 font-mono text-[12.5px] font-semibold tabular-nums transition-colors",
                                active
                                  ? "border-action bg-action-soft text-action-text"
                                  : "border-border bg-surface text-fg-2 hover:border-border-strong hover:text-fg-1",
                              )}
                            >
                              ¥{preset}
                            </button>
                          );
                        })}
                      </div>
                      <Input
                        type="number"
                        min={paymentConfig?.minAmount ?? 1}
                        max={paymentConfig?.maxAmount ?? 100_000}
                        step="any"
                        value={rechargeAmount}
                        onChange={(e) => setRechargeAmount(e.target.value)}
                        placeholder="输入自定义金额（元）"
                        className="font-mono"
                      />
                    </div>

                    {/* Payment Methods */}
                    <div className="space-y-1.5">
                      <span className="text-caption text-fg-2">支付方式</span>
                      <div className="grid grid-cols-2 gap-2">
                        {enabledPaymentMethods.map((method) => {
                          const selected = selectedPaymentType === method.type;
                          return (
                            <button
                              key={method.type}
                              type="button"
                              onClick={() =>
                                setSelectedPaymentType(method.type)
                              }
                              className={cn(
                                "flex items-center justify-between rounded-control border px-3 py-2 text-left text-[12.5px] transition-colors",
                                selected
                                  ? "border-action bg-action-soft font-semibold text-action-text"
                                  : "border-border bg-surface text-fg-2 hover:border-border-strong hover:text-fg-1",
                              )}
                            >
                              <span>
                                {getPaymentMethodLabel(
                                  method.type,
                                  method.name,
                                )}
                              </span>
                              {method.feeRate > 0 && (
                                <span className="font-mono text-[10.5px] text-fg-3">
                                  +{(method.feeRate * 100).toFixed(1)}%
                                </span>
                              )}
                            </button>
                          );
                        })}
                      </div>
                    </div>

                    <div className="flex items-center gap-2 pt-0.5">
                      <Button
                        type="submit"
                        variant="solid"
                        size="regular"
                        className="flex-1"
                        disabled={createOrderMutation.isPending}
                      >
                        {createOrderMutation.isPending ? (
                          <Loader2 className="h-4 w-4 animate-spin" />
                        ) : (
                          <QrCode className="h-4 w-4" />
                        )}
                        立即生成支付订单
                      </Button>
                      <Button
                        type="button"
                        variant="neutral"
                        size="regular"
                        onClick={() => void handleOpenExternal(purchaseUrl)}
                      >
                        官网充值
                        <ExternalLink className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </form>
                )}
              </div>

              <div className="mt-5 flex items-center justify-between border-t border-border pt-3 text-caption text-fg-2">
                <span className="inline-flex items-center gap-1.5">
                  <MessageCircle className="h-3.5 w-3.5 text-action-text" />
                  充值售后与活动福利群：{qqGroup}
                </span>
                <button
                  type="button"
                  onClick={() => {
                    void copyText(qqGroup)
                      .then(() => toast.success(`已复制 QQ 群号：${qqGroup}`))
                      .catch((error) => {
                        toast.error("复制失败", {
                          description: extractErrorMessage(error) || undefined,
                        });
                      });
                  }}
                  className="inline-flex items-center gap-1 font-medium text-action-text hover:underline"
                >
                  <Copy className="h-3 w-3" />
                  复制群号
                </button>
              </div>
            </section>

            {/* CDK Redemption + Redeem History */}
            <section className="zd-card flex flex-col justify-between rounded-panel p-5">
              <div className="space-y-4">
                <div className="flex items-center gap-2.5">
                  <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-subtle text-fg-1">
                    <Gift className="h-4 w-4" />
                  </span>
                  <div>
                    <h3 className="m-0 text-section text-fg-1">
                      卡密 / 活动兑换码核销
                    </h3>
                    <p className="m-0 text-caption text-fg-2">
                      支持余额充值卡、套餐兑换码与活动赠送卡密即时入账
                    </p>
                  </div>
                </div>

                {!isJwt && (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-warning/40 bg-warning-soft/60 px-3 py-2 text-[12px] text-warning-text">
                    <span>
                      {isAccountLoggedIn
                        ? "当前为个人接口密钥（uak_）模式，核销兑换码需使用账密登录（JWT）。"
                        : "核销兑换码需先使用账密登录（JWT）。"}
                    </span>
                    <button
                      type="button"
                      onClick={onOpenLogin}
                      className="font-semibold underline underline-offset-2"
                    >
                      去账密登录
                    </button>
                  </div>
                )}

                <form
                  onSubmit={(e) => void handleRedeem(e)}
                  className="flex items-center gap-2"
                >
                  <Input
                    value={redeemKey}
                    onChange={(e) => setRedeemKey(e.target.value)}
                    placeholder="粘贴卡密或活动兑换码..."
                    disabled={redeemMutation.isPending}
                    className="min-w-0 flex-1 font-mono text-[12.5px]"
                  />
                  <Button
                    type="submit"
                    variant="solid"
                    size="regular"
                    className="shrink-0"
                    disabled={redeemMutation.isPending}
                  >
                    {redeemMutation.isPending ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <CheckCircle2 className="h-3.5 w-3.5" />
                    )}
                    核销兑换
                  </Button>
                </form>

                {/* Redeem History */}
                {isAccountLoggedIn && (
                  <div className="space-y-2 border-t border-border pt-3.5">
                    <div className="flex items-center justify-between text-caption">
                      <span className="inline-flex items-center gap-1.5 font-semibold text-fg-1">
                        <History className="h-3.5 w-3.5 text-fg-2" />
                        最近兑换记录
                      </span>
                      {redeemHistory && redeemHistory.total > 0 && (
                        <span className="text-[11px] text-fg-3">
                          共 {redeemHistory.total} 条
                        </span>
                      )}
                    </div>

                    {redeemHistoryQuery.isLoading ? (
                      <div className="flex items-center gap-1.5 py-2 text-[12px] text-fg-3">
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        加载兑换记录中...
                      </div>
                    ) : redeemHistoryQuery.isError ? (
                      <div className="text-[12px] text-fg-3">
                        暂无法获取兑换历史（
                        {extractErrorMessage(redeemHistoryQuery.error) ||
                          "请稍后重试"}
                        ）
                      </div>
                    ) : !redeemHistory || redeemHistory.items.length === 0 ? (
                      <div className="rounded-control bg-muted/40 px-3 py-2.5 text-[12px] text-fg-3">
                        暂无卡密兑换记录
                      </div>
                    ) : (
                      <div className="space-y-1.5">
                        {redeemHistory.items.map((item) => (
                          <div
                            key={item.id}
                            className="flex items-center justify-between gap-2 rounded-control border border-border bg-muted/30 px-3 py-2 text-[12px]"
                          >
                            <div className="min-w-0">
                              <div className="flex items-center gap-1.5">
                                <span className="rounded bg-subtle px-1.5 py-px text-[10.5px] font-medium text-fg-2">
                                  {getRedeemTypeLabel(item.redeemType)}
                                </span>
                                <span className="truncate font-mono text-fg-1">
                                  {item.code}
                                </span>
                              </div>
                              <div className="mt-0.5 text-[11px] text-fg-3">
                                {formatIsoTime(item.usedAt)}
                                {item.notes ? ` - ${item.notes}` : ""}
                              </div>
                            </div>
                            <span className="shrink-0 font-mono font-semibold tabular-nums text-success-text">
                              +{formatCny(item.value, 2)}
                            </span>
                          </div>
                        ))}
                        {redeemTotalPages > 1 && (
                          <div className="flex items-center justify-end gap-1.5 pt-1 text-[11.5px] text-fg-3">
                            <span>
                              {redeemHistoryPage} / {redeemTotalPages}
                            </span>
                            <Button
                              type="button"
                              variant="quiet"
                              size="icon-compact"
                              disabled={redeemHistoryPage <= 1}
                              onClick={() =>
                                setRedeemHistoryPage((p) => Math.max(1, p - 1))
                              }
                            >
                              <ChevronLeft className="h-3.5 w-3.5" />
                            </Button>
                            <Button
                              type="button"
                              variant="quiet"
                              size="icon-compact"
                              disabled={redeemHistoryPage >= redeemTotalPages}
                              onClick={() =>
                                setRedeemHistoryPage((p) =>
                                  Math.min(redeemTotalPages, p + 1),
                                )
                              }
                            >
                              <ChevronRight className="h-3.5 w-3.5" />
                            </Button>
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                )}
              </div>
            </section>
          </div>

          {/* 5. Single Key Quota & Status Probe Card */}
          <section className="zd-card space-y-3 rounded-panel p-5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <span className="flex h-8 w-8 items-center justify-center rounded-lg bg-subtle text-fg-1">
                  <SearchCheck className="h-4 w-4" />
                </span>
                <div>
                  <h3 className="m-0 text-section text-fg-1">
                    单 Key 实时状态、额度与分组探测
                  </h3>
                  <p className="m-0 text-caption text-fg-2">
                    {isApiKeyMode
                      ? "留空默认探测当前极速 Key，也可粘贴任意 sk- 密钥核验实时状态（支持已过期/耗尽 Key 自查）"
                      : "粘贴任意 sk- 密钥即可核验实时余额、有效期、并发上限、绑定分组与可用模型"}
                  </p>
                </div>
              </div>
              <Button
                type="button"
                variant="quiet"
                size="compact"
                onClick={() =>
                  void handleOpenExternal(
                    buildZhudongSiteUrl(
                      activeBaseUrl,
                      ZHUDONG_SITE_PATHS.keyUsage,
                    ),
                  )
                }
              >
                官网密钥自查页
                <ExternalLink className="h-3.5 w-3.5" />
              </Button>
            </div>

            <form
              onSubmit={(e) => void handleProbeKey(e)}
              className="flex gap-2 pt-1"
            >
              <Input
                type="password"
                value={probeKeyInput}
                onChange={(e) => setProbeKeyInput(e.target.value)}
                placeholder={
                  isApiKeyMode
                    ? "sk-...（留空探测当前极速 Key）"
                    : "粘贴 sk-... 密钥进行探测"
                }
                className="font-mono"
              />
              <Button
                type="submit"
                variant="neutral"
                size="regular"
                disabled={probeMutation.isPending}
                className="shrink-0"
              >
                {probeMutation.isPending && (
                  <Loader2 className="h-4 w-4 animate-spin" />
                )}
                开始探测
              </Button>
            </form>

            {probeResult && (
              <div className="space-y-2 rounded-panel border border-border bg-muted/60 p-3.5 text-caption">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span
                    className={cn(
                      "inline-flex items-center gap-1.5 font-semibold",
                      probeResult.valid
                        ? "text-success-text"
                        : probeResult.httpStatus === 502 ||
                            probeResult.networkError
                          ? "text-warning-text"
                          : "text-danger-text",
                    )}
                  >
                    {probeResult.valid ? (
                      <>
                        <ShieldCheck className="h-4 w-4" />
                        密钥鉴权通过
                      </>
                    ) : probeResult.httpStatus === 502 ? (
                      <>
                        <AlertTriangle className="h-4 w-4" />
                        上游通道临时异常（密钥正常）
                      </>
                    ) : probeResult.networkError ? (
                      <>
                        <AlertTriangle className="h-4 w-4" />
                        网络离线/待探测
                      </>
                    ) : (
                      <>
                        <XCircle className="h-4 w-4" />
                        密钥不可用
                        {probeResult.httpStatus
                          ? ` (HTTP ${probeResult.httpStatus})`
                          : ""}
                      </>
                    )}
                  </span>
                  <span className="font-mono tabular-nums text-fg-3">
                    {probeResult.latencyMs}ms
                  </span>
                </div>

                {probeResult.accountKey ? (
                  <div className="grid grid-cols-2 gap-2 pt-1 text-[12px] sm:grid-cols-4">
                    <div>
                      密钥名称：
                      <strong className="text-fg-1">
                        {probeResult.accountKey.name ||
                          probeResult.accountKey.keyPrefix}
                      </strong>
                    </div>
                    <div>
                      状态：
                      <strong
                        className={
                          probeResult.accountKey.isUsable
                            ? "text-success-text"
                            : "text-danger-text"
                        }
                      >
                        {probeResult.accountKey.isUsable
                          ? "可用"
                          : probeResult.accountKey.unusableCause ||
                            probeResult.accountKey.status}
                      </strong>
                    </div>
                    <div>
                      密钥额度：
                      <strong className="tabular-nums text-fg-1">
                        {!probeResult.accountKey.quotaLimited
                          ? "不限"
                          : `${formatCny(probeResult.accountKey.quotaRemainingCny, 2)} / ${formatCny(probeResult.accountKey.quotaLimitCny, 2)}`}
                      </strong>
                    </div>
                    <div>
                      已消费：
                      <strong className="tabular-nums text-fg-1">
                        {formatCny(probeResult.accountKey.quotaUsedCny, 2)}
                      </strong>
                    </div>
                    {probeResult.accountKey.expiresAt && (
                      <div className="col-span-2 text-fg-2">
                        有效期：
                        <strong className="text-fg-1">
                          {formatIsoTime(probeResult.accountKey.expiresAt)}
                        </strong>
                        {probeResult.accountKey.daysUntilExpiry != null && (
                          <span className="ms-1 text-fg-3">
                            （剩余 {probeResult.accountKey.daysUntilExpiry} 天）
                          </span>
                        )}
                      </div>
                    )}
                    {probeResult.accountKey.groups.length > 0 && (
                      <div className="col-span-2 text-fg-2 sm:col-span-4">
                        绑定分组：
                        <span className="ms-1 font-medium text-fg-1">
                          {probeResult.accountKey.groups
                            .map((g) => g.name)
                            .join("、")}
                        </span>
                      </div>
                    )}
                    {probeResult.models.length > 0 && (
                      <div className="col-span-2 text-fg-2 sm:col-span-4">
                        可用模型数：
                        <strong className="tabular-nums text-fg-1">
                          {probeResult.models.length}
                        </strong>
                        <span className="ms-1.5 font-mono text-[11px] text-fg-3">
                          ({probeResult.models.slice(0, 5).join(", ")}
                          {probeResult.models.length > 5 ? " ..." : ""})
                        </span>
                      </div>
                    )}
                  </div>
                ) : probeResult.valid ? (
                  <div className="grid grid-cols-2 gap-2 pt-1 text-[12px] sm:grid-cols-3">
                    <div>
                      总额度：
                      <strong className="tabular-nums text-fg-1">
                        {probeResult.billingAvailable === false
                          ? "待联网检测"
                          : probeResult.unlimitedQuota ||
                              probeResult.hardLimitUsd >= 100_000_000
                            ? "不限"
                            : formatCny(probeResult.hardLimitUsd, 2)}
                      </strong>
                    </div>
                    <div>
                      已使用：
                      <strong className="tabular-nums text-fg-1">
                        {probeResult.billingAvailable === false
                          ? "—"
                          : formatCny(probeResult.usedUsd, 2)}
                      </strong>
                    </div>
                    <div>
                      可用模型数：
                      <strong className="tabular-nums text-fg-1">
                        {probeResult.models.length}
                      </strong>
                    </div>
                  </div>
                ) : (
                  <div
                    className={
                      probeResult.httpStatus === 502 || probeResult.networkError
                        ? "text-warning-text"
                        : "text-danger-text"
                    }
                  >
                    {probeResult.message || "请检查密钥是否正确或已启用"}
                  </div>
                )}
              </div>
            )}
          </section>
        </div>
      </div>

      {/* Balance Pay Confirmation Modal */}
      <Dialog
        open={Boolean(confirmPlan)}
        onOpenChange={(open) => {
          if (!open && balancePayMutation.isPending) return;
          if (!open) setConfirmPlan(null);
        }}
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>确认使用余额直购</DialogTitle>
            <DialogDescription>
              确认后将直接从您的账户人民币余额中扣除对应金额并即时生效。
            </DialogDescription>
          </DialogHeader>
          {confirmPlan && (
            <div className="space-y-3 px-6 pb-2 text-caption">
              <div className="rounded-control border border-border bg-muted/40 p-3.5 space-y-1.5">
                <div className="text-[14px] font-semibold text-fg-1">
                  {confirmPlan.name}
                </div>
                {confirmPlan.groupName && (
                  <div className="text-fg-2">
                    所属分组：{confirmPlan.groupName}
                  </div>
                )}
                <div className="flex items-center justify-between border-t border-border pt-2">
                  <span className="text-fg-2">商品价格</span>
                  <span className="font-mono text-[16px] font-bold text-fg-1">
                    {formatCny(confirmPlan.price, 2)}
                  </span>
                </div>
                <div className="flex items-center justify-between">
                  <span className="text-fg-2">当前账户余额</span>
                  <span className="font-mono font-semibold text-fg-1">
                    {balanceCny !== null ? formatCny(balanceCny, 2) : "—"}
                  </span>
                </div>
                {balanceCny !== null && (
                  <div className="flex items-center justify-between">
                    <span className="text-fg-2">预计扣款后余额</span>
                    <span
                      className={cn(
                        "font-mono font-semibold",
                        balanceCny < confirmPlan.price
                          ? "text-danger-text"
                          : "text-success-text",
                      )}
                    >
                      {formatCny(balanceCny - confirmPlan.price, 2)}
                    </span>
                  </div>
                )}
              </div>
              {balanceCny !== null && balanceCny < confirmPlan.price && (
                <div className="rounded-control border border-danger/40 bg-danger-soft px-3 py-2 text-[12px] text-danger-text">
                  当前余额不足，请先充值余额或改用在线支付。
                </div>
              )}
            </div>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="neutral"
              disabled={balancePayMutation.isPending}
              onClick={() => setConfirmPlan(null)}
            >
              取消
            </Button>
            <Button
              type="button"
              variant="solid"
              disabled={
                balancePayMutation.isPending ||
                (confirmPlan != null &&
                  balanceCny !== null &&
                  balanceCny < confirmPlan.price)
              }
              onClick={() => void handleConfirmBalancePay()}
            >
              {balancePayMutation.isPending && (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              )}
              确认扣款并开通
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* EasyPay Payment Order Checkout & Polling Dialog */}
      <Dialog
        open={Boolean(activeOrder)}
        onOpenChange={(open) => {
          if (!open) {
            setActiveOrder(null);
            setOrderPollTimedOut(false);
          }
        }}
      >
        <DialogContent className="max-w-md">
          <DialogHeader>
            <DialogTitle>{activeOrderTitle}</DialogTitle>
            <DialogDescription>
              {activeOrder && isOrderCompleted(activeOrder.status)
                ? "支付已完成并自动到账。"
                : "请在系统浏览器或扫码完成支付，系统每 4 秒自动检查到账状态。"}
            </DialogDescription>
          </DialogHeader>

          {activeOrder && (
            <div className="space-y-4 px-6 pb-2">
              <div className="rounded-control border border-border bg-muted/40 p-3.5 text-caption space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="text-fg-2">订单状态</span>
                  <span
                    className={cn(
                      "inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-semibold",
                      isOrderCompleted(activeOrder.status)
                        ? "bg-success-soft text-success-text"
                        : isOrderTerminalFailure(activeOrder.status)
                          ? "bg-danger-soft text-danger-text"
                          : "bg-action-soft text-action-text",
                    )}
                  >
                    {!isOrderCompleted(activeOrder.status) &&
                      !isOrderTerminalFailure(activeOrder.status) &&
                      !orderPollTimedOut && (
                        <Loader2 className="h-3 w-3 animate-spin" />
                      )}
                    {getOrderStatusLabel(activeOrder.status)}
                  </span>
                </div>
                <div className="flex items-center justify-between">
                  <span className="text-fg-2">实付金额</span>
                  <span className="font-mono text-[16px] font-bold text-fg-1">
                    {formatCny(activeOrder.payAmount || activeOrder.amount, 2)}
                  </span>
                </div>
                <div className="flex items-center justify-between">
                  <span className="text-fg-2">支付方式</span>
                  <span className="text-fg-1">
                    {getPaymentMethodLabel(activeOrder.paymentType)}
                  </span>
                </div>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-fg-2">订单号</span>
                  <span className="truncate font-mono text-[11px] text-fg-2">
                    {activeOrder.outTradeNo}
                  </span>
                </div>
                {activeOrder.expiresAt && (
                  <div className="flex items-center justify-between">
                    <span className="text-fg-2">支付截止</span>
                    <span className="inline-flex items-center gap-1 font-mono text-[11px] text-fg-3">
                      <CalendarClock className="h-3 w-3" />
                      {formatIsoTime(activeOrder.expiresAt)}
                    </span>
                  </div>
                )}
              </div>

              {/* QR Code Image or Payment Link */}
              {!isOrderCompleted(activeOrder.status) &&
                !isOrderTerminalFailure(activeOrder.status) && (
                  <div className="space-y-2.5">
                    {activeOrder.qrCode &&
                      isRenderableQrImage(activeOrder.qrCode) && (
                        <div className="flex flex-col items-center gap-2 rounded-control border border-border bg-white p-4">
                          <img
                            src={activeOrder.qrCode}
                            alt="支付二维码"
                            referrerPolicy="no-referrer"
                            className="h-44 w-44 object-contain"
                          />
                          <span className="text-[11.5px] text-neutral-600">
                            请使用{" "}
                            {getPaymentMethodLabel(activeOrder.paymentType)}{" "}
                            扫码支付
                          </span>
                        </div>
                      )}

                    {activeOrder.payUrl &&
                      isSafeZhudongPaymentUrl(activeOrder.payUrl) && (
                        <Button
                          type="button"
                          variant="solid"
                          size="regular"
                          className="w-full"
                          onClick={() =>
                            void handleOpenPaymentUrl(activeOrder.payUrl!)
                          }
                        >
                          <ExternalLink className="h-4 w-4" />
                          在系统浏览器打开支付页
                        </Button>
                      )}

                    {activeOrder.qrCode &&
                      !isRenderableQrImage(activeOrder.qrCode) && (
                        <Button
                          type="button"
                          variant="neutral"
                          size="compact"
                          className="w-full"
                          onClick={() => {
                            void copyText(activeOrder.qrCode!)
                              .then(() => toast.success("已复制支付链接"))
                              .catch(() => undefined);
                          }}
                        >
                          <Copy className="h-3.5 w-3.5" />
                          复制二维码支付链接
                        </Button>
                      )}

                    {orderPollTimedOut && (
                      <div className="rounded-control border border-warning/40 bg-warning-soft/70 px-3 py-2 text-[12px] text-warning-text">
                        自动轮询已超时停止。如您已完成支付，请点击下方「我已支付」手动核验到账状态。
                      </div>
                    )}
                  </div>
                )}
            </div>
          )}

          <DialogFooter>
            {activeOrder &&
            !isOrderCompleted(activeOrder.status) &&
            !isOrderTerminalFailure(activeOrder.status) ? (
              <>
                <Button
                  type="button"
                  variant="quiet"
                  disabled={cancelOrderMutation.isPending}
                  onClick={() => void handleCancelActiveOrder()}
                  className="me-auto text-danger-text hover:bg-danger-soft"
                >
                  {cancelOrderMutation.isPending && (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  )}
                  取消订单
                </Button>
                <Button
                  type="button"
                  variant="neutral"
                  disabled={verifyOrderMutation.isPending}
                  onClick={() => void handleManualVerifyOrder()}
                >
                  {verifyOrderMutation.isPending ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <CheckCircle2 className="h-3.5 w-3.5" />
                  )}
                  我已支付
                </Button>
              </>
            ) : (
              <Button
                type="button"
                variant="solid"
                onClick={() => {
                  setActiveOrder(null);
                  setOrderPollTimedOut(false);
                }}
              >
                完成并关闭
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
