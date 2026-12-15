import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  Copy,
  CreditCard,
  ExternalLink,
  Gift,
  KeyRound,
  Loader2,
  MessageCircle,
  RefreshCw,
  SearchCheck,
  Sparkles,
  Wallet,
} from "lucide-react";
import { toast } from "@/lib/toast";
import { settingsApi } from "@/lib/api/settings";
import {
  DEFAULT_QUOTA_PER_UNIT,
  formatCny,
  getSessionBalanceCny,
  quotaToCurrency,
  type ZhudongKeyBilling,
} from "@/lib/api/zhudong";
import { ZHUDONG_QQ_GROUP, ZHUDONG_SITE_ORIGIN } from "@/config/zhudongCatalog";
import {
  useZhudongProbeApiKey,
  useZhudongQuickKeyBilling,
  useZhudongRedeemCode,
  useZhudongRefreshProfile,
  useZhudongSession,
  useZhudongSiteStatus,
  useZhudongTokens,
  zhudongKeys,
} from "@/hooks/useZhudong";
import { AppPageHeader } from "@/components/shell/AppPageHeader";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { copyText } from "@/lib/clipboard";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";

interface WalletAndBillingViewProps {
  onOpenLogin: () => void;
}

export function WalletAndBillingView({
  onOpenLogin,
}: WalletAndBillingViewProps) {
  const queryClient = useQueryClient();
  const sessionQuery = useZhudongSession();
  const session = sessionQuery.data;
  const isAccountLoggedIn =
    Boolean(session?.authenticated) &&
    (session?.authMode === "web_session" ||
      session?.authMode === "access_token");
  const isApiKeyMode =
    Boolean(session?.authenticated) && session?.authMode === "api_key";

  const activeBaseUrl = (session?.baseUrl || ZHUDONG_SITE_ORIGIN).replace(
    /\/+$/,
    "",
  );
  const siteStatusQuery = useZhudongSiteStatus(activeBaseUrl, true);
  const liveSiteStatus = siteStatusQuery.data?.status;
  const topUpUrl =
    liveSiteStatus?.topUpLink?.trim() || `${activeBaseUrl}/console/topup`;
  const tokenUrl = `${activeBaseUrl}/console/token`;
  const consoleUrl = `${activeBaseUrl}/console`;
  const qqGroup = liveSiteStatus?.qqGroup?.trim() || ZHUDONG_QQ_GROUP;
  const onlineTopupEnabled = liveSiteStatus?.enableOnlineTopup !== false;

  const tokensQuery = useZhudongTokens({
    page: 1,
    size: 100,
    enabled: Boolean(session?.authenticated),
  });
  const quickKeyBillingQuery = useZhudongQuickKeyBilling(isApiKeyMode);

  const refreshMutation = useZhudongRefreshProfile();
  const redeemMutation = useZhudongRedeemCode();
  const probeMutation = useZhudongProbeApiKey();

  const [redeemKey, setRedeemKey] = useState("");
  const [probeKeyInput, setProbeKeyInput] = useState("");
  const [probeResult, setProbeResult] = useState<ZhudongKeyBilling | null>(
    null,
  );
  const mountedRef = useRef(true);
  const redeemingRef = useRef(false);
  const probingRef = useRef(false);
  const probeRunIdRef = useRef(0);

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
  }, [
    session?.authenticated,
    session?.authMode,
    session?.user?.id,
    session?.quickApiKeyMasked,
  ]);

  const quotaPerUnit = session?.quotaPerUnit ?? DEFAULT_QUOTA_PER_UNIT;
  const quickKeyBilling = isApiKeyMode ? quickKeyBillingQuery.data : undefined;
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
    ? (session.user.usedQuotaCny ??
      quotaToCurrency(session.user.usedQuota, quotaPerUnit))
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
            ? "密钥已失效"
            : quickKeyBillingOffline
              ? "离线/待探测"
              : quickKeyBilling?.billingAvailable === false
                ? "待联网检测"
                : quickKeyBilling &&
                    quickKeyBilling.billingAvailable &&
                    quickKeyBilling.hardLimitUsd >= 100_000_000
                  ? "无限额度"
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

  const handleOpenExternal = async (url: string) => {
    try {
      await settingsApi.openExternal(url);
    } catch (error) {
      toast.error("打开外部链接失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleRefresh = async () => {
    try {
      await refreshMutation.mutateAsync();
      toast.success("账户余额与资产信息已同步");
    } catch (error) {
      toast.error("同步账户信息失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleRedeem = async (event: React.FormEvent) => {
    event.preventDefault();
    if (redeemingRef.current) return;
    if (!isAccountLoggedIn) {
      toast.info("请先登录诛冬账户后再核销兑换码");
      onOpenLogin();
      return;
    }
    const cleaned = redeemKey.trim();
    if (!cleaned) {
      toast.error("请输入兑换码");
      return;
    }
    redeemingRef.current = true;
    try {
      const result = await redeemMutation.mutateAsync(cleaned);
      if (result.success) {
        const added =
          result.amountCny > 0
            ? formatCny(result.amountCny)
            : result.quotaAdded > 0
              ? formatCny(quotaToCurrency(result.quotaAdded, quotaPerUnit))
              : "";
        toast.success(result.message || "兑换码核销成功", {
          description: added ? `到账 ${added}` : undefined,
        });
        if (mountedRef.current) {
          setRedeemKey("");
        }
      } else {
        toast.warning(result.message || "兑换未能完成，请检查兑换码状态");
      }
    } catch (error) {
      toast.error("兑换码核销失败", {
        description: extractErrorMessage(error) || undefined,
      });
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
            : "密钥有效，已获取实时额度与可用模型",
        );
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

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <AppPageHeader
        icon={<Wallet className="h-5 w-5 text-action-text" strokeWidth={1.7} />}
        title="充值与兑换"
        subtitle={
          <span className="hidden xl:inline">钱包余额 · 兑换码 · 密钥探测</span>
        }
        actions={
          <div className="flex items-center gap-2">
            {session?.authenticated && (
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
                刷新余额
              </Button>
            )}
            <Button
              type="button"
              variant="solid"
              size="compact"
              disabled={!onlineTopupEnabled}
              title={
                !onlineTopupEnabled
                  ? "站点当前暂未开启在线充值，请使用卡密兑换或联系官方群"
                  : undefined
              }
              onClick={() => void handleOpenExternal(topUpUrl)}
            >
              <ExternalLink className="h-3.5 w-3.5" />
              {onlineTopupEnabled ? "前往官网在线充值" : "在线充值暂未开放"}
            </Button>
          </div>
        }
      />

      <div
        id="main-content"
        className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-stable px-6 pb-10 pt-5"
      >
        <div className="mx-auto flex w-full max-w-[980px] flex-col gap-5">
          {/* Top Balance Hero */}
          <section className="zd-hero rounded-panel p-6">
            <div className="flex flex-wrap items-center justify-between gap-5">
              <div className="space-y-1.5">
                <div className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-semibold zd-amber-pill">
                  <Sparkles className="h-3 w-3" />
                  {isAccountLoggedIn
                    ? `当前账户：${session?.user?.displayName || session?.user?.username || "已登录"}`
                    : session?.authMode === "api_key"
                      ? `单 Key 极速模式 (${session.quickApiKeyMasked || "sk-..."})`
                      : "未登录诛冬账户"}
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
                    {isApiKeyMode ? "密钥剩余额度" : "可用余额"}
                  </span>
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-caption text-fg-2">
                  <span>
                    累计消费：
                    <strong className="font-semibold tabular-nums text-fg-1">
                      {usedCny !== null ? formatCny(usedCny, 2) : "—"}
                    </strong>
                  </span>
                  <span>
                    调用次数：
                    <strong className="font-semibold tabular-nums text-fg-1">
                      {session?.user?.requestCount != null
                        ? session.user.requestCount.toLocaleString()
                        : "—"}
                    </strong>
                  </span>
                  <span>
                    有效密钥：
                    <strong className="font-semibold tabular-nums text-fg-1">
                      {tokensQuery.data
                        ? tokensQuery.data.items.filter(
                            (t) =>
                              t.status === 1 &&
                              !(
                                t.expiredTime > 0 &&
                                t.expiredTime * 1000 <= Date.now()
                              ) &&
                              !(
                                t.id > 0 &&
                                !t.unlimitedQuota &&
                                t.remainQuota <= 0
                              ),
                          ).length
                        : "—"}
                    </strong>
                  </span>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-2.5">
                <Button
                  type="button"
                  variant="solid"
                  size="regular"
                  disabled={!onlineTopupEnabled}
                  title={
                    !onlineTopupEnabled
                      ? "站点当前暂未开启在线充值，请使用卡密兑换或联系官方群"
                      : undefined
                  }
                  onClick={() => void handleOpenExternal(topUpUrl)}
                >
                  <CreditCard className="h-4 w-4" />
                  {onlineTopupEnabled ? "立即在线充值" : "在线充值暂未开放"}
                  <ExternalLink className="h-3.5 w-3.5 opacity-80" />
                </Button>
                {!isAccountLoggedIn && (
                  <Button
                    type="button"
                    variant="neutral"
                    size="regular"
                    onClick={onOpenLogin}
                  >
                    登录查看完整钱包
                  </Button>
                )}
                <Button
                  type="button"
                  variant="neutral"
                  size="regular"
                  onClick={() => void handleOpenExternal(tokenUrl)}
                >
                  <KeyRound className="h-4 w-4" />
                  官网密钥控制台
                </Button>
              </div>
            </div>
          </section>

          {/* Online Top-Up (Primary) + Card Redeem (Secondary) & Key Billing Probe Grid */}
          <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
            {/* Primary Top-Up & Secondary Redeem Card */}
            <section className="zd-card flex flex-col justify-between rounded-panel p-5">
              <div className="space-y-4">
                {/* Primary: Online Top-Up */}
                <div className="space-y-3 rounded-control border border-[var(--zd-brand-border)] bg-action-soft p-4">
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-center gap-2.5">
                      <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-action text-action-fg shadow-v7-sm">
                        <CreditCard className="h-4 w-4" />
                      </span>
                      <div>
                        <div className="flex items-center gap-1.5">
                          <h3 className="m-0 text-section text-fg-1">
                            官网在线充值
                          </h3>
                          <span
                            className={cn(
                              "rounded-full px-2 py-px text-[10.5px] font-semibold",
                              onlineTopupEnabled
                                ? "zd-amber-pill"
                                : "bg-subtle text-fg-3",
                            )}
                          >
                            {onlineTopupEnabled ? "推荐" : "暂未开放"}
                          </span>
                        </div>
                        <p className="m-0 mt-0.5 text-caption text-fg-2">
                          {onlineTopupEnabled
                            ? "支持微信 / 支付宝官网直接充值，秒到账无需手动输卡密"
                            : "站点当前暂未开启在线充值通道，请使用下方卡密兑换或联系群客服"}
                        </p>
                      </div>
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="solid"
                    size="lg"
                    className="w-full"
                    disabled={!onlineTopupEnabled}
                    onClick={() => void handleOpenExternal(topUpUrl)}
                  >
                    <CreditCard className="h-4 w-4" />
                    {onlineTopupEnabled
                      ? "前往官网立即在线充值"
                      : "官网在线充值暂未开放"}
                    <ExternalLink className="h-3.5 w-3.5 opacity-85" />
                  </Button>
                </div>

                {/* Secondary: Card / Activity Redeem Code */}
                <div className="space-y-2.5 border-t border-border pt-3.5">
                  <div className="flex items-center gap-2">
                    <Gift className="h-3.5 w-3.5 text-fg-2" />
                    <span className="text-[13px] font-semibold text-fg-1">
                      卡密 / 活动兑换码
                    </span>
                    <span className="text-[11.5px] text-fg-3">
                      （已有兑换码可在此核销）
                    </span>
                  </div>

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
                      variant="neutral"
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
                </div>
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

            {/* Key Quota Probe Card */}
            <section className="zd-card flex flex-col justify-between rounded-panel p-5">
              <div className="space-y-3">
                <div className="flex items-center gap-2">
                  <span className="flex h-8 w-8 items-center justify-center rounded-lg bg-subtle text-fg-1">
                    <SearchCheck className="h-4 w-4" />
                  </span>
                  <div>
                    <h3 className="m-0 text-section text-fg-1">
                      单 Key 实时额度与模型探测
                    </h3>
                    <p className="m-0 text-caption text-fg-2">
                      {isApiKeyMode
                        ? "留空默认探测当前极速 Key，也可粘贴任意 sk- 密钥核验余额与延迟"
                        : "粘贴任意 sk- 密钥即可核验实时额度、可用模型与网关延迟"}
                    </p>
                  </div>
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
                  <div className="space-y-1.5 rounded-panel border border-border bg-muted/60 p-3 text-caption">
                    <div className="flex items-center justify-between">
                      <span
                        className={cn(
                          "font-semibold",
                          probeResult.valid
                            ? "text-success-text"
                            : probeResult.networkError
                              ? "text-warning-text"
                              : "text-danger-text",
                        )}
                      >
                        {probeResult.valid
                          ? "✓ 密钥鉴权通过"
                          : probeResult.networkError
                            ? "! 离线/待探测"
                            : "× 密钥不可用"}
                      </span>
                      <span className="font-mono tabular-nums text-fg-3">
                        {probeResult.latencyMs}ms
                      </span>
                    </div>
                    {probeResult.valid ? (
                      <div className="grid grid-cols-2 gap-2 pt-1 text-[12px]">
                        <div>
                          总额度：
                          <strong className="tabular-nums text-fg-1">
                            {probeResult.billingAvailable === false
                              ? "待联网检测"
                              : probeResult.billingAvailable &&
                                  probeResult.hardLimitUsd >= 100_000_000
                                ? "无限"
                                : formatCny(probeResult.hardLimitUsd)}
                          </strong>
                        </div>
                        <div>
                          已使用：
                          <strong className="tabular-nums text-fg-1">
                            {probeResult.billingAvailable === false
                              ? "—"
                              : formatCny(probeResult.usedUsd)}
                          </strong>
                        </div>
                        <div className="col-span-2 text-fg-2">
                          可用模型数：
                          <strong className="tabular-nums text-fg-1">
                            {probeResult.models.length}
                          </strong>
                          {probeResult.models.length > 0 && (
                            <span className="ms-1.5 font-mono text-[11px] text-fg-3">
                              ({probeResult.models.slice(0, 4).join(", ")}
                              {probeResult.models.length > 4 ? " ..." : ""})
                            </span>
                          )}
                        </div>
                      </div>
                    ) : (
                      <div
                        className={
                          probeResult.networkError
                            ? "text-warning-text"
                            : "text-danger-text"
                        }
                      >
                        {probeResult.message || "请检查密钥是否正确或已启用"}
                      </div>
                    )}
                  </div>
                )}
              </div>

              <div className="mt-4 flex items-center justify-end border-t border-border pt-3">
                <Button
                  type="button"
                  variant="quiet"
                  size="compact"
                  onClick={() => void handleOpenExternal(consoleUrl)}
                >
                  打开官网控制台总览
                  <ExternalLink className="h-3.5 w-3.5" />
                </Button>
              </div>
            </section>
          </div>
        </div>
      </div>
    </div>
  );
}
