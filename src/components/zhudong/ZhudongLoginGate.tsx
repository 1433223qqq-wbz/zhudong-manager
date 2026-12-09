import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  CheckCircle2,
  ExternalLink,
  Globe,
  KeyRound,
  Layers,
  Loader2,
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
import { zhudongApi, type ZhudongSessionSnapshot } from "@/lib/api/zhudong";
import {
  useZhudongLoginWithAccessToken,
  useZhudongLoginWithApiKey,
  useZhudongOpenLoginWindow,
  useZhudongPricing,
  useZhudongSiteStatus,
} from "@/hooks/useZhudong";
import {
  ZHUDONG_CONSOLE_URL,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_SITE_HOST,
  ZHUDONG_SITE_ORIGIN,
  ZHUDONG_TOKEN_URL,
} from "@/config/zhudongCatalog";
import { extractErrorMessage } from "@/utils/errorUtils";
import { cn } from "@/lib/utils";
import { ZhudongBrandLogo } from "./ZhudongBrandLogo";

type LoginTab = "web" | "token" | "apikey";

interface ZhudongLoginGateProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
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
    desc: "登录会话与令牌加密存于操作系统凭据管理器，绝不裸奔",
  },
  {
    icon: Layers,
    title: "完整融合 CC Switch 引擎",
    desc: "本地反代路由、MCP 矩阵、Skill 仓库与专家模式无缝切换",
  },
];

export function ZhudongLoginGate({
  open,
  onOpenChange,
  onAuthenticated,
  onSkip,
  onOpenTutorial,
  allowSkip = true,
  isAuthenticated = false,
}: ZhudongLoginGateProps) {
  const [tab, setTab] = useState<LoginTab>("web");
  const [accessToken, setAccessToken] = useState("");
  const [userIdInput, setUserIdInput] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [apiKeyGroup, setApiKeyGroup] = useState<string>(
    ZHUDONG_FALLBACK_GROUPS[0].name,
  );
  const [apiKeyLabel, setApiKeyLabel] = useState("诛冬极速密钥");
  const [webHint, setWebHint] = useState<string | null>(null);
  const [pendingWebPath, setPendingWebPath] = useState<
    "/sign-in" | "/sign-up" | null
  >(null);

  const siteStatusQuery = useZhudongSiteStatus(ZHUDONG_SITE_ORIGIN, open);
  const pricingQuery = useZhudongPricing(open);
  const openLoginMutation = useZhudongOpenLoginWindow();
  const accessTokenMutation = useZhudongLoginWithAccessToken();
  const apiKeyMutation = useZhudongLoginWithApiKey();
  const isAuthSubmitting =
    openLoginMutation.isPending ||
    accessTokenMutation.isPending ||
    apiKeyMutation.isPending;

  const onAuthenticatedRef = useRef(onAuthenticated);
  onAuthenticatedRef.current = onAuthenticated;
  const onOpenChangeRef = useRef(onOpenChange);
  onOpenChangeRef.current = onOpenChange;
  const localSubmitRef = useRef(false);
  const siteStatusRefetchRef = useRef(siteStatusQuery.refetch);
  siteStatusRefetchRef.current = siteStatusQuery.refetch;
  const siteReachableRef = useRef(siteStatusQuery.data?.reachable);
  siteReachableRef.current = siteStatusQuery.data?.reachable;
  const siteFetchingRef = useRef(siteStatusQuery.isFetching);
  siteFetchingRef.current = siteStatusQuery.isFetching;

  const hasLivePricing = pricingQuery.data?.source === "live";
  const hasLiveGroupFilter =
    hasLivePricing ||
    Boolean(pricingQuery.data?.groups.some((g) => g.usable === false));

  const apiKeyGroupOptions = useMemo(() => {
    const map = new Map<string, { name: string; ratioText: string }>();
    if (hasLiveGroupFilter && pricingQuery.data) {
      for (const live of pricingQuery.data.groups) {
        const name = live.name?.trim();
        if (!name || live.usable === false) continue;
        const ratioText =
          live.ratioLabel?.trim() ||
          (typeof live.ratio === "number" && live.ratio > 0
            ? `${live.ratio.toFixed(2)}x`
            : "标准倍率");
        map.set(name, { name, ratioText });
      }
      if (map.size === 0) {
        map.set("default", { name: "default", ratioText: "标准倍率" });
      }
      return Array.from(map.values());
    }

    for (const live of pricingQuery.data?.groups ?? []) {
      const name = live.name?.trim();
      if (!name || live.usable === false) continue;
      const ratioText =
        live.ratioLabel?.trim() ||
        (typeof live.ratio === "number" && live.ratio > 0
          ? `${live.ratio.toFixed(2)}x`
          : "标准倍率");
      map.set(name, { name, ratioText });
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

  // Clean up transient form state & hints whenever the modal closes
  useEffect(() => {
    if (!open) {
      setWebHint(null);
      setPendingWebPath(null);
      setAccessToken("");
      setUserIdInput("");
      setApiKey("");
      localSubmitRef.current = false;
    }
  }, [open]);

  // Auto-close LoginGate when web safe login finishes and emits zhudong-web-login-completed
  useEffect(() => {
    if (!open) return;
    let active = true;
    let handled = false;
    let unlisten: (() => void) | undefined;

    const setup = async () => {
      try {
        const off = await zhudongApi.onWebLoginCompleted((payload) => {
          if (!active || handled || localSubmitRef.current) {
            return;
          }
          const snapshot = payload as
            | Partial<ZhudongSessionSnapshot>
            | null
            | undefined;
          if (
            snapshot &&
            typeof snapshot === "object" &&
            "authenticated" in snapshot &&
            snapshot.authenticated !== true
          ) {
            return;
          }
          handled = true;
          onAuthenticatedRef.current?.();
          toast.success("已完成网页安全登录");
          onOpenChangeRef.current(false);
        });
        if (!active) {
          off();
        } else {
          unlisten = off;
        }
      } catch (error) {
        console.debug(
          "[ZhudongLoginGate] Failed to listen web login completion",
          error,
        );
      }
    };

    void setup();
    return () => {
      active = false;
      unlisten?.();
    };
  }, [open]);

  const handleOpenBrowserTokenFallback = async () => {
    const personalUrl = `${ZHUDONG_CONSOLE_URL}/personal`;
    try {
      await settingsApi.openExternal(personalUrl);
      setTab("token");
      toast.info(
        "已在系统浏览器打开官网个人设置：登录后点击「生成系统访问令牌」并粘贴到下方即可完成登录",
      );
    } catch (error) {
      toast.error("打开系统浏览器失败", {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const handleOpenBrowserTokenPage = async (url: string, label: string) => {
    try {
      await settingsApi.openExternal(url);
    } catch (error) {
      toast.error(`打开${label}失败`, {
        description: extractErrorMessage(error) || undefined,
      });
    }
  };

  const siteReachable = siteStatusQuery.data?.reachable;
  const siteLatency = siteStatusQuery.data?.latencyMs;
  const siteError = siteStatusQuery.data?.error;
  const isSiteProbing = siteStatusQuery.isLoading || siteStatusQuery.isFetching;
  const turnstileState: "enabled" | "disabled" | "unknown" =
    siteReachable === true &&
    typeof siteStatusQuery.data?.status?.turnstileCheck === "boolean"
      ? siteStatusQuery.data.status.turnstileCheck
        ? "enabled"
        : "disabled"
      : "unknown";

  const handleOpenWebLogin = async (path: "/sign-in" | "/sign-up") => {
    if (isAuthSubmitting) return;
    setPendingWebPath(path);
    try {
      const result = await openLoginMutation.mutateAsync(path);
      if (result.opened) {
        setWebHint(
          path === "/sign-up"
            ? "已打开官网注册窗口：完成安全滑块、邮箱验证与注册后，页面会自动跳转至登录页，请使用新账号完成登录，登录成功后管家会自动同步账户并关闭窗口。"
            : turnstileState === "enabled"
              ? "已打开官方安全登录窗口：完成人机验证并登录后，管家会自动同步账户并关闭该窗口。"
              : turnstileState === "disabled"
                ? "已打开官方安全登录窗口：输入账号密码直接登录后，管家会自动同步账户并关闭该窗口。"
                : "已打开官方安全登录窗口：完成登录后，管家会自动同步账户并关闭该窗口。",
        );
        toast.info(
          path === "/sign-up"
            ? "请在弹出窗口中完成注册并登录"
            : "请在弹出的官方窗口中完成安全登录",
        );
      }
    } catch (error) {
      toast.error("打开安全登录窗口失败", {
        description: extractErrorMessage(error) || undefined,
      });
    } finally {
      setPendingWebPath(null);
    }
  };

  const handleAccessTokenLogin = async (event: React.FormEvent) => {
    event.preventDefault();
    if (localSubmitRef.current || isAuthSubmitting) return;
    const token = accessToken.trim();
    if (!token) {
      toast.error("请先输入系统访问令牌（Access Token）");
      return;
    }
    const rawUserId = userIdInput.trim();
    let parsedUserId: number | undefined;
    if (rawUserId) {
      if (!/^\d+$/.test(rawUserId)) {
        toast.error("User ID 必须是正整数");
        return;
      }
      const parsed = Number.parseInt(rawUserId, 10);
      if (!Number.isSafeInteger(parsed) || parsed <= 0) {
        toast.error("User ID 必须是大于 0 的正整数");
        return;
      }
      parsedUserId = parsed;
    }

    localSubmitRef.current = true;
    try {
      await accessTokenMutation.mutateAsync({
        baseUrl: ZHUDONG_SITE_ORIGIN,
        accessToken: token,
        userId: parsedUserId,
      });
      toast.success("已通过系统访问令牌登录诛冬API");
      setAccessToken("");
      setUserIdInput("");
      onAuthenticated?.();
      onOpenChange(false);
    } catch (error) {
      toast.error("访问令牌验证失败", {
        description: extractErrorMessage(error) || undefined,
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
      toast.error("API Key 校验失败", {
        description: extractErrorMessage(error) || undefined,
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
        className="max-h-[90vh] max-w-[820px] overflow-y-auto border border-border p-0"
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
                  同步站内余额与分组密钥，告别手动改 JSON / TOML，点击即生效。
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
              {/* Top Header Bar with unmistakable close button */}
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

              {/* Tab selector */}
              <div className="grid grid-cols-3 gap-1 rounded-panel bg-subtle p-1">
                {(
                  [
                    { id: "web", label: "网页安全登录", badge: "推荐" },
                    { id: "token", label: "系统访问令牌" },
                    { id: "apikey", label: "单 Key 极速" },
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

              {/* Tab 1: Web Safe Login */}
              {tab === "web" && (
                <div className="space-y-4">
                  <div className="space-y-1.5">
                    <h3 className="m-0 text-[16px] font-semibold text-fg-1">
                      通过官网安全窗口登录
                    </h3>
                    <p className="m-0 text-caption leading-relaxed text-fg-2">
                      将打开独立内置窗口前往{" "}
                      <span className="font-mono text-fg-1">
                        {ZHUDONG_SITE_HOST}/sign-in
                      </span>
                      。
                      {turnstileState === "enabled"
                        ? "您可以在窗口中自然完成 Cloudflare Turnstile 人机验证，登录成功后管家会自动捕获会话并关闭窗口。"
                        : turnstileState === "disabled"
                          ? "登录免人机验证、输入账号密码即可秒登，登录成功后管家会自动捕获会话并关闭窗口。"
                          : "在弹出的官方窗口中完成登录后，管家会自动捕获会话并关闭窗口。"}
                    </p>
                  </div>

                  <div className="rounded-panel border border-border bg-muted/60 p-3.5 text-caption text-fg-2 space-y-2">
                    <div className="flex items-center gap-2 font-medium text-fg-1">
                      <CheckCircle2 className="h-4 w-4 text-success" />
                      <span>登录后自动解锁全部站内能力</span>
                    </div>
                    <ul className="m-0 list-disc space-y-1 ps-5 text-[12px]">
                      <li>实时显示账户余额与兑换码核销</li>
                      <li>直接读取并新建各商业分组 API 密钥</li>
                      <li>查看站内真实账单明细与模型消耗排行</li>
                    </ul>
                  </div>

                  {webHint && (
                    <div className="rounded-panel border border-border bg-primary/15 px-3.5 py-2.5 text-[12px] text-action-text">
                      {webHint}
                    </div>
                  )}

                  <div className="flex flex-col gap-2.5 pt-1">
                    <Button
                      type="button"
                      variant="solid"
                      size="lg"
                      className="w-full"
                      disabled={isAuthSubmitting}
                      onClick={() => void handleOpenWebLogin("/sign-in")}
                    >
                      {openLoginMutation.isPending &&
                      pendingWebPath === "/sign-in" ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <Globe className="h-4 w-4" />
                      )}
                      打开网页安全登录窗口
                      <ExternalLink className="h-3.5 w-3.5 opacity-80" />
                    </Button>

                    <Button
                      type="button"
                      variant="neutral"
                      size="regular"
                      className="w-full"
                      disabled={isAuthSubmitting}
                      onClick={() => void handleOpenWebLogin("/sign-up")}
                    >
                      {openLoginMutation.isPending &&
                      pendingWebPath === "/sign-up" ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <UserPlus className="h-4 w-4" />
                      )}
                      还没有账号？前往注册（新用户赠 ¥1 体验额度）
                    </Button>

                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-border/80 bg-subtle/60 px-3 py-2 text-[12px] text-fg-2">
                      <span>
                        {turnstileState === "enabled"
                          ? "弹窗内人机验证慢或失败？"
                          : "内置窗口加载慢或登录异常？"}
                      </span>
                      <button
                        type="button"
                        disabled={isAuthSubmitting}
                        onClick={() => void handleOpenBrowserTokenFallback()}
                        className="inline-flex items-center gap-1 font-medium text-action-text hover:underline disabled:opacity-50"
                      >
                        用系统浏览器登录并粘贴令牌
                        <ExternalLink className="h-3 w-3" />
                      </button>
                    </div>
                  </div>
                </div>
              )}

              {/* Tab 2: Access Token */}
              {tab === "token" && (
                <form
                  onSubmit={(e) => void handleAccessTokenLogin(e)}
                  className="space-y-4"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="space-y-1">
                      <h3 className="m-0 text-[16px] font-semibold text-fg-1">
                        系统访问令牌登录
                      </h3>
                      <p className="m-0 text-caption leading-relaxed text-fg-2">
                        在系统浏览器登录官网「个人设置 →
                        系统访问令牌」生成令牌粘贴到下方即可，
                        {turnstileState === "enabled"
                          ? "完全不受弹窗人机验证影响。"
                          : "无需使用内置登录窗口。"}
                      </p>
                    </div>
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={() =>
                        void handleOpenBrowserTokenPage(
                          `${ZHUDONG_CONSOLE_URL}/personal`,
                          "官网个人设置",
                        )
                      }
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                      去浏览器获取令牌
                    </Button>
                  </div>

                  <div className="space-y-3">
                    <label className="block space-y-1.5">
                      <span className="text-caption font-medium text-fg-1">
                        系统访问令牌（Access Token）
                      </span>
                      <Input
                        type="password"
                        value={accessToken}
                        onChange={(e) => setAccessToken(e.target.value)}
                        placeholder="粘贴从个人设置生成的系统访问令牌..."
                        className="font-mono"
                      />
                    </label>

                    <label className="block space-y-1.5">
                      <span className="text-caption font-medium text-fg-1">
                        用户 ID（可选，New-Api-User）
                      </span>
                      <Input
                        inputMode="numeric"
                        value={userIdInput}
                        onChange={(e) => setUserIdInput(e.target.value)}
                        placeholder="留空则自动探测，若校验提示需要再填写"
                        className="font-mono"
                      />
                    </label>
                  </div>

                  <Button
                    type="submit"
                    variant="solid"
                    size="lg"
                    className="w-full"
                    disabled={isAuthSubmitting}
                  >
                    {accessTokenMutation.isPending ? (
                      <Loader2 className="h-4 w-4 animate-spin" />
                    ) : (
                      <ShieldCheck className="h-4 w-4" />
                    )}
                    验证并保存登录状态
                  </Button>
                </form>
              )}

              {/* Tab 3: Quick API Key Mode */}
              {tab === "apikey" && (
                <form
                  onSubmit={(e) => void handleApiKeyLogin(e)}
                  className="space-y-4"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="space-y-1">
                      <h3 className="m-0 text-[16px] font-semibold text-fg-1">
                        单 Key 免登极速模式
                      </h3>
                      <p className="m-0 text-caption leading-relaxed text-fg-2">
                        已有 <span className="font-mono">sk-...</span>{" "}
                        密钥？无需登录网站账号，粘贴后立即一键配置所有客户端、本地路由、MCP
                        与 Skills。
                      </p>
                    </div>
                    <Button
                      type="button"
                      variant="neutral"
                      size="compact"
                      onClick={() =>
                        void handleOpenBrowserTokenPage(
                          ZHUDONG_TOKEN_URL,
                          "官网密钥页",
                        )
                      }
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                      打开官网密钥页
                    </Button>
                  </div>

                  <div className="space-y-3">
                    <label className="block space-y-1.5">
                      <span className="text-caption font-medium text-fg-1">
                        诛冬 API Key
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
                          所属分组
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
