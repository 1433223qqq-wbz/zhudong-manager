import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  ExternalLink,
  Eye,
  EyeOff,
  KeyRound,
  Layers,
  Loader2,
  Lock,
  PlayCircle,
  RefreshCw,
  ShieldCheck,
  Sparkles,
  UserPlus,
  X,
  Zap,
} from "lucide-react";
import { toast } from "@/lib/toast";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Dialog, DialogContent, DialogTitle } from "@/components/ui/dialog";
import { settingsApi } from "@/lib/api/settings";
import { isServerPricingSource, parseZhudongError } from "@/lib/api/zhudong";
import {
  useZhudongLoginWith2fa,
  useZhudongLoginWithApiKey,
  useZhudongLoginWithPassword,
  useZhudongLoginWithPersonalApiKey,
  useZhudongPricing,
  useZhudongSiteStatus,
} from "@/hooks/useZhudong";
import {
  formatGroupRatioText,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_FORGOT_PASSWORD_URL,
  ZHUDONG_KEYS_URL,
  ZHUDONG_LOGIN_URL,
  ZHUDONG_PROFILE_URL,
  ZHUDONG_REGISTER_URL,
  ZHUDONG_SITE_HOST,
  ZHUDONG_SITE_ORIGIN,
} from "@/config/zhudongCatalog";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";
import { ZhudongBrandLogo } from "./ZhudongBrandLogo";

export type ZhudongLoginTab = "password" | "personal_key" | "apikey";

interface PendingTwoFactorState {
  tempToken: string;
  userEmailMasked: string | null;
  requiredFactors: string[];
  passedFactors: string[];
  nextFactor: string | null;
  identifier: string;
  password: string;
}

interface ZhudongLoginGateProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  initialTab?: ZhudongLoginTab;
  onAuthenticated?: () => void;
  onSkip?: () => void;
  onOpenTutorial?: () => void;
  allowSkip?: boolean;
  isAuthenticated?: boolean;
}

const HIGHLIGHTS = [
  {
    icon: Zap,
    title: "一键接入 12+ 编程 Agent",
    desc: "Claude Code、Codex、OpenCode、DeepSeek 等自动写入配置",
  },
  {
    icon: ShieldCheck,
    title: "系统凭据库安全托管",
    desc: "会话令牌与明文推理密钥加密存于操作系统凭据库，绝不裸奔",
  },
  {
    icon: Layers,
    title: "Sub2API 原生体验",
    desc: "1:1 人民币余额、双通道并发、套餐订阅、易支付与实时峰谷直连",
  },
];

const LOGIN_SUBMIT_DEBOUNCE_MS = 1_200;

export function ZhudongLoginGate({
  open,
  onOpenChange,
  initialTab = "password",
  onAuthenticated,
  onSkip,
  onOpenTutorial,
  allowSkip = true,
  isAuthenticated = false,
}: ZhudongLoginGateProps) {
  const [tab, setTab] = useState<ZhudongLoginTab>(initialTab);

  // Tab 1: Native Password + 2FA
  const [identifier, setIdentifier] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [twoFactorState, setTwoFactorState] =
    useState<PendingTwoFactorState | null>(null);
  const [totpCode, setTotpCode] = useState("");
  const [authNotice, setAuthNotice] = useState<{
    kind: "warning" | "info";
    text: string;
    action?: "switch_uak" | "open_login";
  } | null>(null);
  const [cooldownSeconds, setCooldownSeconds] = useState(0);

  // Tab 2: Personal API Key (uak_)
  const [personalApiKey, setPersonalApiKey] = useState("");
  const [showPersonalKey, setShowPersonalKey] = useState(false);

  // Tab 3: Quick API Key (sk-)
  const [apiKey, setApiKey] = useState("");
  const [apiKeyGroup, setApiKeyGroup] = useState<string>(
    ZHUDONG_FALLBACK_GROUPS[0].name,
  );
  const [apiKeyLabel, setApiKeyLabel] = useState("诛冬极速密钥");

  const siteStatusQuery = useZhudongSiteStatus(ZHUDONG_SITE_ORIGIN, open);
  const pricingQuery = useZhudongPricing(open);
  const passwordMutation = useZhudongLoginWithPassword();
  const twoFactorMutation = useZhudongLoginWith2fa();
  const personalKeyMutation = useZhudongLoginWithPersonalApiKey();
  const apiKeyMutation = useZhudongLoginWithApiKey();

  const isAuthSubmitting =
    passwordMutation.isPending ||
    twoFactorMutation.isPending ||
    personalKeyMutation.isPending ||
    apiKeyMutation.isPending;

  const localSubmitRef = useRef(false);
  const lastPasswordAttemptAtRef = useRef(0);
  const totpInputRef = useRef<HTMLInputElement | null>(null);
  const siteStatusRefetchRef = useRef(siteStatusQuery.refetch);
  siteStatusRefetchRef.current = siteStatusQuery.refetch;
  const siteReachableRef = useRef(siteStatusQuery.data?.reachable);
  siteReachableRef.current = siteStatusQuery.data?.reachable;
  const siteFetchingRef = useRef(siteStatusQuery.isFetching);
  siteFetchingRef.current = siteStatusQuery.isFetching;

  const publicSettings = siteStatusQuery.data?.status?.publicSettings;
  const passkeyEnabled = publicSettings?.passkeyEnabled !== false;
  const registrationEnabled = publicSettings?.registrationEnabled !== false;
  const passwordResetEnabled = publicSettings?.passwordResetEnabled !== false;

  const hasLivePricing = isServerPricingSource(pricingQuery.data?.source);
  const hasLiveGroupFilter =
    hasLivePricing ||
    Boolean(pricingQuery.data?.groups.some((g) => g.usable === false));

  const apiKeyGroupOptions = useMemo(() => {
    const map = new Map<string, { name: string; ratioText: string }>();
    if (hasLiveGroupFilter && pricingQuery.data) {
      for (const live of pricingQuery.data.groups) {
        const name = live.name?.trim();
        if (!name || live.usable === false) continue;
        map.set(name, { name, ratioText: formatGroupRatioText(live) });
      }
      if (map.size === 0) {
        map.set("default", { name: "default", ratioText: "标准倍率" });
      }
      return Array.from(map.values());
    }

    for (const live of pricingQuery.data?.groups ?? []) {
      const name = live.name?.trim();
      if (!name || live.usable === false) continue;
      map.set(name, { name, ratioText: formatGroupRatioText(live) });
    }
    if (!map.has("default")) {
      map.set("default", { name: "default", ratioText: "标准倍率" });
    }
    for (const fallback of ZHUDONG_FALLBACK_GROUPS) {
      if (!map.has(fallback.name)) {
        map.set(fallback.name, {
          name: fallback.name,
          ratioText: fallback.ratioText,
        });
      }
    }
    return Array.from(map.values());
  }, [hasLiveGroupFilter, pricingQuery.data]);

  useEffect(() => {
    if (
      apiKeyGroupOptions.length > 0 &&
      !apiKeyGroupOptions.some((g) => g.name === apiKeyGroup)
    ) {
      setApiKeyGroup(apiKeyGroupOptions[0].name);
    }
  }, [apiKeyGroup, apiKeyGroupOptions]);

  // Sync initialTab when opening modal
  useEffect(() => {
    if (open) {
      setTab(initialTab);
    }
  }, [open, initialTab]);

  // Refetch site status when re-opening modal after an unreachable result
  useEffect(() => {
    if (
      open &&
      siteReachableRef.current === false &&
      !siteFetchingRef.current
    ) {
      void siteStatusRefetchRef.current();
    }
  }, [open]);

  // Focus TOTP input when entering 2FA step
  useEffect(() => {
    if (twoFactorState) {
      const timer = window.setTimeout(() => {
        totpInputRef.current?.focus();
      }, 60);
      return () => window.clearTimeout(timer);
    }
  }, [twoFactorState]);

  // Countdown timer for login rate-limit cooldown
  useEffect(() => {
    if (cooldownSeconds <= 0) return;
    const timer = window.setInterval(() => {
      setCooldownSeconds((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1_000);
    return () => window.clearInterval(timer);
  }, [cooldownSeconds]);

  // Clear all sensitive form inputs & transient state whenever the modal closes
  useEffect(() => {
    if (!open) {
      setPassword("");
      setShowPassword(false);
      setTwoFactorState(null);
      setTotpCode("");
      setAuthNotice(null);
      setPersonalApiKey("");
      setShowPersonalKey(false);
      setApiKey("");
      localSubmitRef.current = false;
    }
  }, [open]);

  const handleOpenExternal = async (url: string, label: string) => {
    try {
      await settingsApi.openExternal(url);
    } catch (error) {
      toast.error(`打开${label}失败`, {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const applyRateLimitCooldown = (error: unknown) => {
    const parsed = parseZhudongError(error);
    if (parsed.code === "RATE_LIMITED") {
      const waitSec = Math.max(
        5,
        Math.min(120, parsed.retryAfterSeconds ?? 15),
      );
      setCooldownSeconds(waitSec);
      setAuthNotice({
        kind: "warning",
        text: `登录请求过于频繁（服务端限流 6 次/分钟），请等待 ${waitSec} 秒后再试，或改用「个人接口密钥 (uak_)」登录。`,
        action: "switch_uak",
      });
      return parsed;
    }
    if (parsed.code === "CAPTCHA_REQUIRED") {
      setAuthNotice({
        kind: "warning",
        text: "当前站点登录触发了人机验证：桌面端不重写验证码，请在系统浏览器完成网页登录并生成个人接口密钥 (uak_) 粘贴接入。",
        action: "switch_uak",
      });
      return parsed;
    }
    return parsed;
  };

  const handlePasswordLogin = async (event: React.FormEvent) => {
    event.preventDefault();
    if (localSubmitRef.current || isAuthSubmitting || cooldownSeconds > 0) {
      return;
    }
    const now = Date.now();
    if (now - lastPasswordAttemptAtRef.current < LOGIN_SUBMIT_DEBOUNCE_MS) {
      return;
    }

    const trimmedIdentifier = identifier.trim();
    if (!trimmedIdentifier) {
      toast.error("请输入邮箱或用户名");
      return;
    }
    if (!password) {
      toast.error("请输入登录密码");
      return;
    }

    lastPasswordAttemptAtRef.current = now;
    localSubmitRef.current = true;
    setAuthNotice(null);

    try {
      const result = await passwordMutation.mutateAsync({
        baseUrl: ZHUDONG_SITE_ORIGIN,
        identifier: trimmedIdentifier,
        password,
      });

      if (result.requires2fa && result.tempToken) {
        setTwoFactorState({
          tempToken: result.tempToken,
          userEmailMasked: result.userEmailMasked,
          requiredFactors: result.requiredFactors ?? [],
          passedFactors: result.passedFactors ?? [],
          nextFactor: result.nextFactor,
          identifier: trimmedIdentifier,
          password,
        });
        setTotpCode("");
        if (result.nextFactor?.toLowerCase() === "passkey") {
          setAuthNotice({
            kind: "info",
            text: "您的账号下一步验证方式为 Passkey。桌面端暂不支持浏览器通行密钥，可切换至「个人接口密钥 (uak_)」直接登录。",
            action: "switch_uak",
          });
        } else {
          toast.info("需要两步验证，请输入 6 位动态验证码");
        }
        return;
      }

      toast.success("已成功登录诛冬账户");
      setPassword("");
      setTwoFactorState(null);
      setTotpCode("");
      onAuthenticated?.();
      onOpenChange(false);
    } catch (error) {
      const parsed = applyRateLimitCooldown(error);
      toast.error("账密登录失败", {
        description: parsed.message || extractErrorMessage(error) || undefined,
      });
    } finally {
      localSubmitRef.current = false;
    }
  };

  const handleTwoFactorLogin = async (event: React.FormEvent) => {
    event.preventDefault();
    if (
      !twoFactorState ||
      localSubmitRef.current ||
      isAuthSubmitting ||
      cooldownSeconds > 0
    ) {
      return;
    }
    const now = Date.now();
    if (now - lastPasswordAttemptAtRef.current < LOGIN_SUBMIT_DEBOUNCE_MS) {
      return;
    }

    const cleanedCode = totpCode.replace(/\s+/g, "");
    if (!/^\d{6}$/.test(cleanedCode)) {
      toast.error("请输入完整的 6 位数字 TOTP 动态验证码");
      return;
    }

    lastPasswordAttemptAtRef.current = now;
    localSubmitRef.current = true;
    setAuthNotice(null);

    try {
      await twoFactorMutation.mutateAsync({
        baseUrl: ZHUDONG_SITE_ORIGIN,
        tempToken: twoFactorState.tempToken,
        totpCode: cleanedCode,
        identifier: twoFactorState.identifier,
        password: twoFactorState.password,
      });
      toast.success("两步验证通过，已成功登录诛冬账户");
      setPassword("");
      setTwoFactorState(null);
      setTotpCode("");
      onAuthenticated?.();
      onOpenChange(false);
    } catch (error) {
      const parsed = applyRateLimitCooldown(error);
      if (
        parsed.code === "SESSION_BINDING_MISMATCH" ||
        parsed.code === "TEMP_TOKEN_EXPIRED" ||
        parsed.code === "UNAUTHORIZED"
      ) {
        setTwoFactorState(null);
        setTotpCode("");
      }
      toast.error("两步验证失败", {
        description: parsed.message || extractErrorMessage(error) || undefined,
      });
    } finally {
      localSubmitRef.current = false;
    }
  };

  const handlePersonalApiKeyLogin = async (event: React.FormEvent) => {
    event.preventDefault();
    if (localSubmitRef.current || isAuthSubmitting) return;
    const cleaned = personalApiKey.trim();
    if (!cleaned) {
      toast.error("请先粘贴 uak_ 开头的个人接口密钥");
      return;
    }
    if (cleaned.startsWith("sk-")) {
      toast.error(
        "这看起来是推理 API Key（sk-），请切换至「API Key 极速」标签接入",
      );
      setTab("apikey");
      setApiKey(cleaned);
      setPersonalApiKey("");
      return;
    }
    if (!cleaned.startsWith("uak_")) {
      toast.error("请使用 uak_ 开头的个人接口密钥", {
        description:
          "旧版访问令牌已停止推荐，请前往官网「个人设置」生成 uak_ 密钥。",
      });
      return;
    }

    localSubmitRef.current = true;
    try {
      const snapshot = await personalKeyMutation.mutateAsync({
        baseUrl: ZHUDONG_SITE_ORIGIN,
        personalApiKey: cleaned,
      });
      toast.success(
        snapshot.allowApiKeyWrite
          ? "已通过个人接口密钥登录（已授权管理 API Key）"
          : "已通过个人接口密钥登录（当前为只读模式）",
      );
      setPersonalApiKey("");
      onAuthenticated?.();
      onOpenChange(false);
    } catch (error) {
      const parsed = parseZhudongError(error);
      toast.error("个人接口密钥校验失败", {
        description: parsed.message || extractErrorMessage(error) || undefined,
      });
    } finally {
      localSubmitRef.current = false;
    }
  };

  const handleApiKeyLogin = async (event: React.FormEvent) => {
    event.preventDefault();
    if (localSubmitRef.current || isAuthSubmitting) return;
    const cleaned = apiKey.trim();
    if (!cleaned) {
      toast.error("请先粘贴 sk- 开头的 API Key");
      return;
    }
    if (cleaned.startsWith("uak_")) {
      toast.info("检测到 uak_ 个人接口密钥，已自动切换至「个人接口密钥」标签");
      setTab("personal_key");
      setPersonalApiKey(cleaned);
      setApiKey("");
      return;
    }

    localSubmitRef.current = true;
    try {
      await apiKeyMutation.mutateAsync({
        baseUrl: ZHUDONG_SITE_ORIGIN,
        apiKey: cleaned,
        group: apiKeyGroup,
        label: apiKeyLabel.trim() || "诛冬极速密钥",
      });
      toast.success("已进入单 Key 极速模式，可立即一键配置全部 AI 应用");
      setApiKey("");
      onAuthenticated?.();
      onOpenChange(false);
    } catch (error) {
      const parsed = parseZhudongError(error);
      toast.error("API Key 校验失败", {
        description: parsed.message || extractErrorMessage(error) || undefined,
      });
    } finally {
      localSubmitRef.current = false;
    }
  };

  const handleClose = () => {
    if (!allowSkip || isAuthSubmitting) return;
    onSkip?.();
    onOpenChange(false);
  };

  const siteReachable = siteStatusQuery.data?.reachable;
  const siteLatency = siteStatusQuery.data?.latencyMs;
  const siteError = siteStatusQuery.data?.error;
  const isSiteProbing = siteStatusQuery.isLoading || siteStatusQuery.isFetching;

  return (
    <Dialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) {
          handleClose();
          return;
        }
        onOpenChange(true);
      }}
    >
      <DialogContent
        zIndex="nested"
        aria-describedby={undefined}
        className="max-h-[90vh] max-w-[840px] overflow-y-auto border border-border p-0"
        onInteractOutside={(e) => {
          if (!allowSkip || isAuthSubmitting) {
            e.preventDefault();
          }
        }}
        onEscapeKeyDown={(e) => {
          if (!allowSkip || isAuthSubmitting) {
            e.preventDefault();
          }
        }}
      >
        <DialogTitle className="sr-only">登录诛冬AI管家</DialogTitle>
        <div className="grid grid-cols-1 md:grid-cols-[296px_minmax(0,1fr)]">
          {/* Left Ivory Gallery Brand Panel */}
          <div className="zd-hero relative flex flex-col justify-between border-b border-border p-5 md:border-b-0 md:border-e">
            <div className="space-y-4">
              <ZhudongBrandLogo size={30} subtitle="ZHUDONG WORKSPACE" />

              <div className="space-y-1.5">
                <div className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-semibold tracking-wider uppercase zd-amber-pill">
                  <Sparkles className="h-3 w-3" />
                  ONE GATEWAY · EVERY AGENT
                </div>
                <h2 className="m-0 text-[18px] font-semibold leading-snug tracking-tight text-fg-1">
                  把诛冬API 装进每一款 AI 编码工具
                </h2>
                <p className="m-0 text-caption leading-relaxed text-fg-2">
                  同步站内人民币余额、订阅套餐与分组密钥，告别手动改 JSON /
                  TOML，点击即生效。
                </p>
              </div>

              <div className="space-y-2.5 pt-0.5">
                {HIGHLIGHTS.map((item) => {
                  const Icon = item.icon;
                  return (
                    <div key={item.title} className="flex items-start gap-2.5">
                      <span className="mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-action-soft text-action-text">
                        <Icon className="h-3.5 w-3.5" />
                      </span>
                      <div className="min-w-0">
                        <div className="text-[12.5px] font-semibold text-fg-1">
                          {item.title}
                        </div>
                        <div className="text-[11.5px] leading-snug text-fg-2">
                          {item.desc}
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>

            <div className="mt-5 space-y-3">
              {onOpenTutorial && (
                <button
                  type="button"
                  onClick={onOpenTutorial}
                  className="flex w-full items-center justify-between gap-2 rounded-control border border-[var(--zd-brand-border)] bg-action-soft px-3 py-2 text-start text-[12px] font-semibold text-action-text transition-[border-color,background-color,transform] duration-150 hover:border-[var(--zd-brand)] active:scale-[0.985]"
                >
                  <span className="inline-flex items-center gap-2">
                    <PlayCircle className="h-4 w-4 shrink-0" />
                    <span>观看 3 分钟上手视频教程</span>
                  </span>
                  <ArrowRight className="h-3.5 w-3.5 shrink-0 opacity-80" />
                </button>
              )}

              <div className="space-y-1.5 border-t border-border pt-3 text-[11.5px] text-fg-3">
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 font-mono">
                    <span
                      className={cn(
                        "h-2 w-2 rounded-full",
                        isSiteProbing
                          ? "bg-warning animate-pulse"
                          : siteReachable === true
                            ? "bg-success"
                            : siteReachable === false
                              ? "bg-danger"
                              : "bg-warning",
                      )}
                    />
                    {ZHUDONG_SITE_HOST}
                  </span>
                  {isSiteProbing ? (
                    <span className="inline-flex items-center gap-1 tabular-nums">
                      <Loader2 className="h-3 w-3 animate-spin" />
                      检测网关中...
                    </span>
                  ) : siteReachable ? (
                    <span className="tabular-nums">
                      在线{siteLatency ? ` · ${siteLatency}ms` : ""}
                    </span>
                  ) : (
                    <button
                      type="button"
                      onClick={() => void siteStatusQuery.refetch()}
                      title={
                        siteError
                          ? `${siteError}（点击重新检测）`
                          : "点击重新检测网关连通性"
                      }
                      className="inline-flex items-center gap-1 rounded px-1 py-0.5 text-danger-text transition-colors hover:bg-danger-soft hover:underline"
                    >
                      <RefreshCw className="h-3 w-3" />
                      <span>网关离线 · 点击重试</span>
                    </button>
                  )}
                </div>
                {!isSiteProbing && siteReachable === false && siteError && (
                  <p
                    title={siteError}
                    className="m-0 line-clamp-2 break-all text-[11px] leading-snug text-danger-text/90"
                  >
                    {siteError}
                  </p>
                )}
              </div>
            </div>
          </div>

          {/* Right Auth Methods Panel */}
          <div className="flex flex-col justify-between bg-surface p-6">
            <div className="space-y-4">
              {/* Top Header Bar */}
              <div className="flex items-center justify-between gap-3">
                <div className="text-[13px] font-semibold text-fg-2">
                  {isAuthenticated ? "切换诛冬账户 / 登录模式" : "登录诛冬账户"}
                </div>
                {allowSkip && (
                  <Button
                    type="button"
                    variant="neutral"
                    size="compact"
                    aria-label="关闭登录窗口"
                    disabled={isAuthSubmitting}
                    onClick={handleClose}
                    className="gap-1 px-2.5 text-fg-1"
                  >
                    <X className="h-3.5 w-3.5" />
                    <span>关闭</span>
                  </Button>
                )}
              </div>

              {/* 3-Mode Tab Selector */}
              <div className="grid grid-cols-3 gap-1 rounded-panel bg-subtle p-1">
                {(
                  [
                    { id: "password", label: "账密登录", badge: "推荐" },
                    { id: "personal_key", label: "个人接口密钥" },
                    { id: "apikey", label: "API Key 极速" },
                  ] as const
                ).map((item) => {
                  const active = tab === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      disabled={isAuthSubmitting}
                      onClick={() => {
                        if (isAuthSubmitting) return;
                        setTab(item.id);
                        setAuthNotice(null);
                        if (item.id !== "password") {
                          setTwoFactorState(null);
                          setTotpCode("");
                        }
                      }}
                      className={cn(
                        "flex items-center justify-center gap-1 rounded-[7px] px-2 py-2 text-[12.5px] font-medium transition-all disabled:cursor-not-allowed disabled:opacity-50",
                        active
                          ? "bg-surface text-fg-1 shadow-v7-sm font-semibold"
                          : "text-fg-2 hover:text-fg-1",
                      )}
                    >
                      <span>{item.label}</span>
                      {"badge" in item && item.badge && (
                        <span className="rounded-full bg-action-soft px-1.5 py-px text-[10px] font-semibold text-action-text">
                          {item.badge}
                        </span>
                      )}
                    </button>
                  );
                })}
              </div>

              {/* Tab 1: Native Password + 2FA Login */}
              {tab === "password" &&
                (twoFactorState ? (
                  <form
                    onSubmit={(e) => void handleTwoFactorLogin(e)}
                    className="space-y-4"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="space-y-1">
                        <h3 className="m-0 text-[16px] font-semibold text-fg-1">
                          两步验证（2FA TOTP）
                        </h3>
                        <p className="m-0 text-caption leading-relaxed text-fg-2">
                          {twoFactorState.userEmailMasked ? (
                            <>
                              账号{" "}
                              <span className="font-mono text-fg-1">
                                {twoFactorState.userEmailMasked}
                              </span>{" "}
                              已开启两步验证，请输入身份验证器中的 6
                              位动态验证码。
                            </>
                          ) : (
                            "您的账号已开启两步验证，请输入身份验证器中的 6 位动态验证码。"
                          )}
                        </p>
                      </div>
                      <Button
                        type="button"
                        variant="quiet"
                        size="compact"
                        disabled={isAuthSubmitting}
                        onClick={() => {
                          setTwoFactorState(null);
                          setTotpCode("");
                          setAuthNotice(null);
                        }}
                      >
                        <ArrowLeft className="h-3.5 w-3.5" />
                        返回
                      </Button>
                    </div>

                    {authNotice && (
                      <div className="flex flex-wrap items-start justify-between gap-2 rounded-panel border border-warning/40 bg-warning-soft/50 px-3 py-2.5 text-[12px] text-fg-1">
                        <span className="inline-flex items-start gap-2">
                          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warning-text" />
                          <span>{authNotice.text}</span>
                        </span>
                        {authNotice.action === "switch_uak" && (
                          <button
                            type="button"
                            onClick={() => {
                              setTwoFactorState(null);
                              setTab("personal_key");
                              setAuthNotice(null);
                            }}
                            className="font-semibold text-action-text hover:underline"
                          >
                            改用 uak_ 密钥
                          </button>
                        )}
                      </div>
                    )}

                    <label className="block space-y-1.5">
                      <span className="text-caption font-medium text-fg-1">
                        6 位动态验证码（TOTP）
                      </span>
                      <Input
                        ref={totpInputRef}
                        inputMode="numeric"
                        autoComplete="one-time-code"
                        maxLength={6}
                        value={totpCode}
                        onChange={(e) =>
                          setTotpCode(
                            e.target.value.replace(/[^\d]/g, "").slice(0, 6),
                          )
                        }
                        placeholder="请输入 6 位数字验证码"
                        className="font-mono text-center text-[18px] tracking-[0.35em]"
                      />
                    </label>

                    <Button
                      type="submit"
                      variant="solid"
                      size="lg"
                      className="w-full"
                      disabled={
                        isAuthSubmitting ||
                        cooldownSeconds > 0 ||
                        totpCode.length !== 6
                      }
                    >
                      {twoFactorMutation.isPending ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <ShieldCheck className="h-4 w-4" />
                      )}
                      {cooldownSeconds > 0
                        ? `请等待 ${cooldownSeconds}s 后重试`
                        : "验证并完成登录"}
                    </Button>
                  </form>
                ) : (
                  <form
                    onSubmit={(e) => void handlePasswordLogin(e)}
                    className="space-y-4"
                  >
                    <div className="space-y-1">
                      <h3 className="m-0 text-[16px] font-semibold text-fg-1">
                        账号密码原生登录
                      </h3>
                      <p className="m-0 text-caption leading-relaxed text-fg-2">
                        直连 Sub2API 安全认证接口，解锁余额充值、套餐订阅、CDK
                        核销、API 密钥创建/轮换与完整用量分析。
                      </p>
                    </div>

                    {authNotice && (
                      <div className="flex flex-wrap items-start justify-between gap-2 rounded-panel border border-warning/40 bg-warning-soft/50 px-3 py-2.5 text-[12px] text-fg-1">
                        <span className="inline-flex items-start gap-2">
                          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warning-text" />
                          <span>{authNotice.text}</span>
                        </span>
                        <div className="flex items-center gap-3">
                          {authNotice.action === "switch_uak" && (
                            <button
                              type="button"
                              onClick={() => {
                                setTab("personal_key");
                                setAuthNotice(null);
                              }}
                              className="font-semibold text-action-text hover:underline"
                            >
                              切换 uak_ 登录
                            </button>
                          )}
                          <button
                            type="button"
                            onClick={() =>
                              void handleOpenExternal(
                                ZHUDONG_LOGIN_URL,
                                "官网登录页",
                              )
                            }
                            className="inline-flex items-center gap-1 font-medium text-fg-2 hover:text-fg-1 hover:underline"
                          >
                            打开官网
                            <ExternalLink className="h-3 w-3" />
                          </button>
                        </div>
                      </div>
                    )}

                    <div className="space-y-3">
                      <label className="block space-y-1.5">
                        <span className="text-caption font-medium text-fg-1">
                          邮箱 / 用户名
                        </span>
                        <Input
                          type="text"
                          autoComplete="username"
                          value={identifier}
                          onChange={(e) => setIdentifier(e.target.value)}
                          placeholder="输入注册邮箱或用户名"
                        />
                      </label>

                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <label
                            htmlFor="zhudong-login-password"
                            className="text-caption font-medium text-fg-1"
                          >
                            登录密码
                          </label>
                          {passwordResetEnabled && (
                            <button
                              type="button"
                              disabled={isAuthSubmitting}
                              onClick={() =>
                                void handleOpenExternal(
                                  ZHUDONG_FORGOT_PASSWORD_URL,
                                  "找回密码页",
                                )
                              }
                              className="inline-flex items-center gap-1 text-[11.5px] font-medium text-action-text hover:underline disabled:opacity-50"
                            >
                              忘记密码？
                              <ExternalLink className="h-3 w-3" />
                            </button>
                          )}
                        </div>
                        <div className="relative">
                          <Input
                            id="zhudong-login-password"
                            type={showPassword ? "text" : "password"}
                            autoComplete="current-password"
                            value={password}
                            onChange={(e) => setPassword(e.target.value)}
                            placeholder="输入账号密码"
                            className="pe-9"
                          />
                          <button
                            type="button"
                            tabIndex={-1}
                            aria-label={showPassword ? "隐藏密码" : "显示密码"}
                            onClick={() => setShowPassword((prev) => !prev)}
                            className="absolute inset-y-0 end-0 flex items-center px-2.5 text-fg-3 hover:text-fg-1"
                          >
                            {showPassword ? (
                              <EyeOff className="h-3.5 w-3.5" />
                            ) : (
                              <Eye className="h-3.5 w-3.5" />
                            )}
                          </button>
                        </div>
                      </div>
                    </div>

                    <div className="space-y-2.5 pt-0.5">
                      <Button
                        type="submit"
                        variant="solid"
                        size="lg"
                        className="w-full"
                        disabled={isAuthSubmitting || cooldownSeconds > 0}
                      >
                        {passwordMutation.isPending ? (
                          <Loader2 className="h-4 w-4 animate-spin" />
                        ) : (
                          <Lock className="h-4 w-4" />
                        )}
                        {cooldownSeconds > 0
                          ? `限流冷却中（${cooldownSeconds}s）`
                          : "安全登录诛冬账户"}
                      </Button>

                      {registrationEnabled && (
                        <Button
                          type="button"
                          variant="neutral"
                          size="regular"
                          className="w-full"
                          disabled={isAuthSubmitting}
                          onClick={() =>
                            void handleOpenExternal(
                              ZHUDONG_REGISTER_URL,
                              "官网注册页",
                            )
                          }
                        >
                          <UserPlus className="h-4 w-4" />
                          还没有账号？前往官网注册
                          <ExternalLink className="h-3.5 w-3.5 opacity-75" />
                        </Button>
                      )}

                      {passkeyEnabled && (
                        <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border/80 bg-subtle/60 px-3 py-2 text-[11.5px] text-fg-2">
                          <span>使用 Passkey 登录或希望免会话指纹漂移？</span>
                          <button
                            type="button"
                            disabled={isAuthSubmitting}
                            onClick={() => setTab("personal_key")}
                            className="font-semibold text-action-text hover:underline disabled:opacity-50"
                          >
                            改用个人接口密钥 (uak_)
                          </button>
                        </div>
                      )}
                    </div>
                  </form>
                ))}

              {/* Tab 2: Personal API Key (uak_) */}
              {tab === "personal_key" && (
                <form
                  onSubmit={(e) => void handlePersonalApiKeyLogin(e)}
                  className="space-y-4"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="space-y-1">
                      <h3 className="m-0 text-[16px] font-semibold text-fg-1">
                        个人接口密钥（uak_）
                      </h3>
                      <p className="m-0 text-caption leading-relaxed text-fg-2">
                        长期有效、无需 User ID、完全不受网络切换或 Passkey
                        影响。前往官网「个人设置」一键生成后粘贴到下方即可接入。
                      </p>
                    </div>
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={() =>
                        void handleOpenExternal(
                          ZHUDONG_PROFILE_URL,
                          "官网个人设置",
                        )
                      }
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                      去官网生成 uak_
                    </Button>
                  </div>

                  <div className="rounded-panel border border-border bg-muted/60 p-3 text-[12px] text-fg-2 space-y-1.5">
                    <div className="flex items-center gap-1.5 font-medium text-fg-1">
                      <CheckCircle2 className="h-3.5 w-3.5 text-success" />
                      <span>使用提示</span>
                    </div>
                    <ul className="m-0 list-disc space-y-1 ps-5">
                      <li>
                        默认只读可同步余额、模型广场、订阅与用量；在官网开启「允许管理
                        API Key」后即可在管家内免密码新建/轮换密钥。
                      </li>
                      <li>
                        在线支付、余额买套餐与兑换码核销仅支持「账密登录」模式。
                      </li>
                    </ul>
                  </div>

                  <div className="space-y-1.5">
                    <label
                      htmlFor="zhudong-personal-api-key"
                      className="block text-caption font-medium text-fg-1"
                    >
                      个人接口密钥（以 uak_ 开头）
                    </label>
                    <div className="relative">
                      <Input
                        id="zhudong-personal-api-key"
                        type={showPersonalKey ? "text" : "password"}
                        value={personalApiKey}
                        onChange={(e) => setPersonalApiKey(e.target.value)}
                        placeholder="uak_..."
                        className="pe-9 font-mono"
                      />
                      <button
                        type="button"
                        tabIndex={-1}
                        aria-label={showPersonalKey ? "隐藏密钥" : "显示密钥"}
                        onClick={() => setShowPersonalKey((prev) => !prev)}
                        className="absolute inset-y-0 end-0 flex items-center px-2.5 text-fg-3 hover:text-fg-1"
                      >
                        {showPersonalKey ? (
                          <EyeOff className="h-3.5 w-3.5" />
                        ) : (
                          <Eye className="h-3.5 w-3.5" />
                        )}
                      </button>
                    </div>
                  </div>

                  <Button
                    type="submit"
                    variant="solid"
                    size="lg"
                    className="w-full"
                    disabled={isAuthSubmitting}
                  >
                    {personalKeyMutation.isPending ? (
                      <Loader2 className="h-4 w-4 animate-spin" />
                    ) : (
                      <ShieldCheck className="h-4 w-4" />
                    )}
                    验证并保存个人密钥
                  </Button>
                </form>
              )}

              {/* Tab 3: Quick API Key Mode (sk-) */}
              {tab === "apikey" && (
                <form
                  onSubmit={(e) => void handleApiKeyLogin(e)}
                  className="space-y-4"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="space-y-1">
                      <h3 className="m-0 text-[16px] font-semibold text-fg-1">
                        API Key 免登录快速体验
                      </h3>
                      <p className="m-0 text-caption leading-relaxed text-fg-2">
                        已有 <span className="font-mono">sk-...</span>{" "}
                        推理密钥？免登账号直接通过{" "}
                        <span className="font-mono">/v1/account/*</span>{" "}
                        自查额度与分组，并一键配置所有客户端。
                      </p>
                    </div>
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={() =>
                        void handleOpenExternal(ZHUDONG_KEYS_URL, "官网密钥页")
                      }
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                      打开官网密钥页
                    </Button>
                  </div>

                  <div className="space-y-3">
                    <label className="block space-y-1.5">
                      <span className="text-caption font-medium text-fg-1">
                        诛冬推理 API Key
                      </span>
                      <Input
                        type="password"
                        value={apiKey}
                        onChange={(e) => setApiKey(e.target.value)}
                        placeholder="sk-..."
                        className="font-mono"
                      />
                    </label>

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                      <label className="block space-y-1.5">
                        <span className="text-caption font-medium text-fg-1">
                          默认所属分组（连接后自动校准）
                        </span>
                        <Select
                          value={apiKeyGroup}
                          onValueChange={setApiKeyGroup}
                        >
                          <SelectTrigger>
                            <SelectValue />
                          </SelectTrigger>
                          <SelectContent>
                            {apiKeyGroupOptions.map((g) => (
                              <SelectItem key={g.name} value={g.name}>
                                {g.name} ({g.ratioText})
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </label>

                      <label className="block space-y-1.5">
                        <span className="text-caption font-medium text-fg-1">
                          备注名称
                        </span>
                        <Input
                          value={apiKeyLabel}
                          onChange={(e) => setApiKeyLabel(e.target.value)}
                          placeholder="例如：主力 Claude Key"
                        />
                      </label>
                    </div>
                  </div>

                  <Button
                    type="submit"
                    variant="solid"
                    size="lg"
                    className="w-full"
                    disabled={isAuthSubmitting}
                  >
                    {apiKeyMutation.isPending ? (
                      <Loader2 className="h-4 w-4 animate-spin" />
                    ) : (
                      <KeyRound className="h-4 w-4" />
                    )}
                    校验密钥并极速进入
                  </Button>
                </form>
              )}
            </div>

            {/* Footer skip / back action */}
            <div className="mt-5 flex flex-wrap items-center justify-between gap-3 border-t border-border pt-3.5">
              <span className="text-[12px] text-fg-2">
                {isAuthenticated
                  ? "随时可在左侧账户卡片切换账号或登录方式"
                  : "不登录也可管理本地工具，随时可在左侧栏重新登录"}
              </span>
              {allowSkip && (
                <Button
                  type="button"
                  variant="neutral"
                  size="regular"
                  disabled={isAuthSubmitting}
                  onClick={handleClose}
                  className="shrink-0 gap-1.5 font-medium"
                >
                  {isAuthenticated ? (
                    <>
                      <ArrowLeft className="h-3.5 w-3.5" />
                      <span>取消并返回</span>
                    </>
                  ) : (
                    <>
                      <span>暂不登录，先去管理本地工具</span>
                      <ArrowRight className="h-3.5 w-3.5" />
                    </>
                  )}
                </Button>
              )}
            </div>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
