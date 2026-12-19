import type { AppId } from "@/lib/api/types";
import {
  isSubscriptionGroup,
  type ZhudongDesktopInstallerAppId,
  type ZhudongModelCategory,
} from "@/lib/api/zhudong";
import type { ToolName } from "@/components/apps/useToolManagement";

export const ZHUDONG_SITE_HOST = "zdai.xyz";
export const ZHUDONG_SITE_ORIGIN = "https://zdai.xyz";
export const ZHUDONG_OPENAI_BASE = `${ZHUDONG_SITE_ORIGIN}/v1`;
export const ZHUDONG_DOCS_URL = `${ZHUDONG_SITE_ORIGIN}/docs`;

export const ZHUDONG_SITE_PATHS = {
  login: "/login",
  register: "/register",
  forgotPassword: "/forgot-password",
  purchase: "/purchase",
  keys: "/keys",
  profile: "/profile",
  subscriptions: "/subscriptions",
  usage: "/usage",
  modelPlaza: "/model-plaza",
  monitor: "/monitor",
  affiliate: "/affiliate",
  keyUsage: "/key-usage",
  docs: "/docs",
} as const;

export const ZHUDONG_LOGIN_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.login}`;
export const ZHUDONG_REGISTER_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.register}`;
export const ZHUDONG_FORGOT_PASSWORD_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.forgotPassword}`;
export const ZHUDONG_PURCHASE_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.purchase}`;
export const ZHUDONG_KEYS_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.keys}`;
export const ZHUDONG_PROFILE_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.profile}`;
export const ZHUDONG_SUBSCRIPTIONS_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.subscriptions}`;
export const ZHUDONG_USAGE_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.usage}`;
export const ZHUDONG_MODEL_PLAZA_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.modelPlaza}`;
export const ZHUDONG_MONITOR_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.monitor}`;
export const ZHUDONG_AFFILIATE_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.affiliate}`;
export const ZHUDONG_KEY_USAGE_URL = `${ZHUDONG_SITE_ORIGIN}${ZHUDONG_SITE_PATHS.keyUsage}`;

export const ZHUDONG_SITE_URLS = {
  login: ZHUDONG_LOGIN_URL,
  register: ZHUDONG_REGISTER_URL,
  forgotPassword: ZHUDONG_FORGOT_PASSWORD_URL,
  purchase: ZHUDONG_PURCHASE_URL,
  keys: ZHUDONG_KEYS_URL,
  profile: ZHUDONG_PROFILE_URL,
  subscriptions: ZHUDONG_SUBSCRIPTIONS_URL,
  usage: ZHUDONG_USAGE_URL,
  modelPlaza: ZHUDONG_MODEL_PLAZA_URL,
  monitor: ZHUDONG_MONITOR_URL,
  affiliate: ZHUDONG_AFFILIATE_URL,
  keyUsage: ZHUDONG_KEY_USAGE_URL,
  docs: ZHUDONG_DOCS_URL,
} as const;

function hasUnsafeControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

export function normalizeSafeZhudongOrigin(
  baseUrl: string | null | undefined,
): string {
  const raw = baseUrl?.trim();
  if (!raw || hasUnsafeControlChars(raw)) return ZHUDONG_SITE_ORIGIN;
  try {
    const parsed = new URL(raw);
    if (
      (parsed.protocol !== "https:" && parsed.protocol !== "http:") ||
      !parsed.hostname ||
      parsed.username ||
      parsed.password
    ) {
      return ZHUDONG_SITE_ORIGIN;
    }
    const basePath = parsed.pathname.replace(/\/+$/, "");
    return `${parsed.protocol}//${parsed.host}${basePath === "/" ? "" : basePath}`;
  } catch {
    return ZHUDONG_SITE_ORIGIN;
  }
}

export function buildZhudongSiteUrl(
  baseUrl: string | null | undefined,
  path: string,
): string {
  const origin = normalizeSafeZhudongOrigin(baseUrl);
  const rawPath = path.trim();
  if (!rawPath || hasUnsafeControlChars(rawPath)) {
    return origin;
  }
  // Reject protocol-relative (`//evil.com`), backslash (`/\evil`), or scheme-prefixed (`javascript:...`, `https://evil.com`) paths
  if (
    rawPath.startsWith("//") ||
    rawPath.includes("\\") ||
    /^[a-z][a-z0-9+.-]*:/i.test(rawPath)
  ) {
    return origin;
  }
  const relativePath = rawPath.replace(/^\/+/, "");
  if (!relativePath) {
    return origin;
  }
  try {
    const originUrl = new URL(`${origin}/`);
    const resolved = new URL(relativePath, originUrl);
    if (resolved.origin !== originUrl.origin) {
      return origin;
    }
    if (
      originUrl.pathname !== "/" &&
      !resolved.pathname.startsWith(originUrl.pathname)
    ) {
      return origin;
    }
    return resolved.toString().replace(/\/+$/, "") || origin;
  } catch {
    return origin;
  }
}

/**
 * Safely resolve an external URL (e.g. server-configured `docUrl` / `docsLink`):
 * - Accepts explicit `https:` / `http:` URLs without embedded credentials
 * - Accepts single-slash relative site paths (`/docs`) resolved against `baseUrl`
 * - Rejects `javascript:`, `file:`, `data:`, protocol-relative `//`, or malformed values
 */
export function resolveZhudongExternalUrl(
  rawUrl: string | null | undefined,
  baseUrl: string | null | undefined,
  fallbackUrl: string = ZHUDONG_SITE_ORIGIN,
): string {
  const trimmed = rawUrl?.trim();
  if (!trimmed || hasUnsafeControlChars(trimmed)) {
    return fallbackUrl;
  }
  if (trimmed.startsWith("/") && !trimmed.startsWith("//")) {
    return buildZhudongSiteUrl(baseUrl, trimmed);
  }
  try {
    const parsed = new URL(trimmed);
    if (
      (parsed.protocol !== "https:" && parsed.protocol !== "http:") ||
      !parsed.hostname ||
      parsed.username ||
      parsed.password
    ) {
      return fallbackUrl;
    }
    return parsed.toString();
  } catch {
    return fallbackUrl;
  }
}

/**
 * Strict payment checkout URL validator: requires HTTPS, valid hostname,
 * and rejects embedded credentials or control characters.
 */
export function isSafeZhudongPaymentUrl(
  rawUrl: string | null | undefined,
): boolean {
  const trimmed = rawUrl?.trim();
  if (!trimmed || hasUnsafeControlChars(trimmed)) return false;
  try {
    const parsed = new URL(trimmed);
    return (
      parsed.protocol === "https:" &&
      Boolean(parsed.hostname) &&
      !parsed.username &&
      !parsed.password
    );
  } catch {
    return false;
  }
}

/**
 * Strict payment QR image source validator:
 * - Allows only raster base64 data URIs (png/jpeg/webp/gif) — blocks `data:image/svg+xml`
 * - Allows only HTTPS raster image URLs without embedded credentials — blocks `http:` & `.svg`
 */
export function isSafeQrImageSource(
  qrCode: string | null | undefined,
): boolean {
  const trimmed = qrCode?.trim();
  if (!trimmed || hasUnsafeControlChars(trimmed)) return false;
  if (
    /^data:image\/(png|jpe?g|webp|gif);base64,[A-Za-z0-9+/=\s]+$/i.test(trimmed)
  ) {
    return true;
  }
  try {
    const parsed = new URL(trimmed);
    if (
      parsed.protocol !== "https:" ||
      !parsed.hostname ||
      parsed.username ||
      parsed.password
    ) {
      return false;
    }
    return /\.(png|jpe?g|webp|gif)$/i.test(parsed.pathname);
  } catch {
    return false;
  }
}

export const ZHUDONG_TUTORIAL_VIDEO_URL = `${ZHUDONG_SITE_ORIGIN}/client/tutorial.mp4`;
export const ZHUDONG_TUTORIAL_PAGE_URL = `${ZHUDONG_SITE_ORIGIN}/client/#tutorial`;
export const ZHUDONG_QQ_GROUP = "685293105";
export const ZHUDONG_SHELL_STORAGE_KEY = "zhudong-shell-mode";

export interface ZhudongTutorialChapter {
  timeSec: number;
  timeLabel: string;
  title: string;
}

export const ZHUDONG_TUTORIAL_CHAPTERS: readonly ZhudongTutorialChapter[] = [
  { timeSec: 0, timeLabel: "00:00", title: "下载与系统安装" },
  { timeSec: 31, timeLabel: "00:31", title: "三种账号登录方式" },
  { timeSec: 54, timeLabel: "00:54", title: "在线充值与密钥探测" },
  { timeSec: 73, timeLabel: "01:13", title: "安装与启动客户端" },
  { timeSec: 96, timeLabel: "01:36", title: "新建密钥并接入测试" },
  { timeSec: 141, timeLabel: "02:21", title: "一键全家桶与切回官方" },
  { timeSec: 164, timeLabel: "02:44", title: "今日/七日账单与倍率" },
  { timeSec: 191, timeLabel: "03:11", title: "双主题切换与自动更新" },
];

export type ZhudongShellMode = "zhudong" | "expert";

export type ZhudongManagedAppId = AppId | "dsh-desktop";

export interface ZhudongAppSpec {
  id: ZhudongManagedAppId;
  /** 底层配置同步目标应用 ID（默认等于 id；如 dsh-desktop 与 dsh 共用 DSH 配置引擎） */
  configAppId?: AppId;
  name: string;
  shortName: string;
  tagline: string;
  protocol:
    | "Anthropic 原生"
    | "OpenAI Responses"
    | "OpenAI 兼容"
    | "Gemini 原生"
    | "双协议";
  endpoint: string;
  endpointNote: string;
  recommendedGroups: string[];
  defaultModel: string;
  suggestedModels: string[];
  supportsOfficialSwitch: boolean;
  supportsLocalProxy: boolean;
  supportsTerminalLaunch: boolean;
  isDesktopClient?: boolean;
  desktopInstallerId?: ZhudongDesktopInstallerAppId;
  glyphBadge?: "terminal" | "desktop";
  featured?: boolean;
  toolName?: ToolName;
  configPathHint: string;
}

export function getZhudongConfigAppId(
  app: Pick<ZhudongAppSpec, "id" | "configAppId">,
): AppId {
  return app.configAppId ?? (app.id as AppId);
}

export const ZHUDONG_APPS: readonly ZhudongAppSpec[] = [
  {
    id: "workbuddy",
    name: "WorkBuddy",
    shortName: "WorkBuddy",
    tagline: "腾讯官方桌面端 AI 办公与代码助手，下载安装后自动接入诛冬线路",
    protocol: "OpenAI 兼容",
    endpoint: `${ZHUDONG_OPENAI_BASE}/chat/completions`,
    endpointNote:
      "自动写入 WorkBuddy models.json 完整 /v1/chat/completions 端点（兼容新旧版本及 .workbuddy / .workbuddy-ai），配置后点「重启并打开」生效",
    recommendedGroups: [
      "ChatGPT【企业】pro",
      "deepseek",
      "deepseek科研",
      "无审查国模",
      "GLM",
      "MiniMax科研分组",
      "Claude Code官方纯血max-可外接",
      "诛冬重型科研",
    ],
    defaultModel: "gpt-6.2-sol",
    suggestedModels: [
      "gpt-6.2-sol",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "deepseek-v4.1-flash-abliterated",
      "glm-5.4",
      "glm-5.3",
      "MiniMax-M4",
      "claude-sonnet-5-5",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    isDesktopClient: true,
    desktopInstallerId: "workbuddy",
    featured: true,
    configPathHint: "~/.workbuddy/models.json",
  },
  {
    id: "dsh",
    name: "DeepSeek 官方桌面端",
    shortName: "DeepSeek",
    tagline: "DeepSeek 官方原版桌面客户端，常驻 0.12x 低倍率或官 Key 峰谷优惠",
    protocol: "OpenAI 兼容",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote:
      "推荐绑定 deepseek 或 deepseek官key 分组，配置与 DSH Desktop 实时互通",
    recommendedGroups: [
      "deepseek",
      "deepseek科研",
      "deepseek官key",
      "无审查国模",
      "诛冬重型科研",
      "deepseek不限量科研卡专属",
      "deepseek不限量卡专属",
      "deepseek低速高并发不限量科研卡专属",
      "deepseek低速高并发不限量卡专属",
    ],
    defaultModel: "deepseek-v4.1-flash",
    suggestedModels: [
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "deepseek-v4.1-flash-abliterated",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    isDesktopClient: true,
    desktopInstallerId: "dsh",
    featured: true,
    toolName: "dsh",
    configPathHint: "~/.dsh/profiles",
  },
  {
    id: "dsh-desktop",
    configAppId: "dsh",
    name: "DSH Desktop",
    shortName: "DSH Desktop",
    tagline:
      "开源插件化 DSH 桌面增强版（DSH NEXT），自带插件市场、多 Profile 与恢复模式，国内高速直连下载",
    protocol: "OpenAI 兼容",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote:
      "自动写入 ~/.dsh（含自定义 Profile 与独立数据目录），配置后点「重启并打开」立即生效",
    recommendedGroups: [
      "deepseek",
      "deepseek科研",
      "deepseek官key",
      "无审查国模",
      "诛冬重型科研",
      "deepseek不限量科研卡专属",
      "deepseek不限量卡专属",
      "deepseek低速高并发不限量科研卡专属",
      "deepseek低速高并发不限量卡专属",
    ],
    defaultModel: "deepseek-v4.1-flash",
    suggestedModels: [
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "deepseek-v4.1-flash-abliterated",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    isDesktopClient: true,
    desktopInstallerId: "dsh-desktop",
    glyphBadge: "desktop",
    featured: true,
    configPathHint: "~/.dsh/profiles/desktop",
  },
  {
    id: "opencode",
    name: "OpenCode",
    shortName: "OpenCode",
    tagline:
      "开源多协议桌面端编程助手，一份配置畅切 Anthropic 与 OpenAI 双通道",
    protocol: "双协议",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote: "支持同时挂载 Anthropic 原生（根域名）与 OpenAI 兼容（/v1）",
    recommendedGroups: [
      "Claude Code官方纯血max-可外接",
      "ChatGPT【企业】pro",
      "deepseek",
      "MiniMax科研分组",
    ],
    defaultModel: "claude-sonnet-5-5",
    suggestedModels: [
      "claude-sonnet-5-5",
      "claude-opus-5-5",
      "gpt-6.2-astra",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    isDesktopClient: true,
    desktopInstallerId: "opencode",
    toolName: "opencode",
    configPathHint: "~/.config/opencode/opencode.json",
  },
  {
    id: "claude-desktop",
    name: "Claude Desktop",
    shortName: "Claude 桌面",
    tagline: "桌面端 Claude 协作与 MCP 工作台，经本地路由无侵入桥接诛冬网关",
    protocol: "Anthropic 原生",
    endpoint: ZHUDONG_SITE_ORIGIN,
    endpointNote: "切换配置后点击「重启并打开客户端」即可立即生效",
    recommendedGroups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "Claude Kiro 科研",
    ],
    defaultModel: "claude-sonnet-5-5",
    suggestedModels: [
      "claude-sonnet-5-5",
      "claude-opus-5-5",
      "claude-haiku-5-5",
    ],
    supportsOfficialSwitch: true,
    supportsLocalProxy: true,
    supportsTerminalLaunch: false,
    isDesktopClient: true,
    desktopInstallerId: "claude-desktop",
    configPathHint: "Claude Desktop Managed Profile",
  },
  {
    id: "claude",
    name: "Claude Code",
    shortName: "Claude Code",
    tagline: "Anthropic 官方智能编码助手，支持 1M 上下文与最高 95% 提示词缓存",
    protocol: "Anthropic 原生",
    endpoint: ZHUDONG_SITE_ORIGIN,
    endpointNote: "必须填写根域名，切勿追加 /v1（自动拼接 /v1/messages）",
    recommendedGroups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "Claude Kiro 科研",
    ],
    defaultModel: "claude-sonnet-5-5",
    suggestedModels: [
      "claude-sonnet-5-5",
      "claude-opus-5-5",
      "claude-sonnet-4-6",
      "claude-opus-4-6",
      "claude-haiku-5-5",
    ],
    supportsOfficialSwitch: true,
    supportsLocalProxy: true,
    supportsTerminalLaunch: true,
    toolName: "claude",
    configPathHint: "~/.claude/settings.json",
  },
  {
    id: "codex",
    name: "Codex 桌面端",
    shortName: "Codex",
    tagline:
      "OpenAI 官方桌面端编程助手（内置 Codex 编程工作台），走 /v1/responses 协议，擅长重构与测试修复",
    protocol: "OpenAI Responses",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote:
      "包含 /v1，自动配置 wire_api = responses 与模型目录（cc-switch-model-catalog.json），切换模型后点「重启并打开」立即在 Codex 模型列表生效",
    recommendedGroups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro"],
    defaultModel: "gpt-6.2-astra",
    suggestedModels: [
      "gpt-6.2-astra",
      "gpt-6.3-astra",
      "gpt-6-astra",
      "gpt-6.2-sol",
      "gpt-6-sol",
      "gpt-5.6-sol",
    ],
    supportsOfficialSwitch: true,
    supportsLocalProxy: true,
    supportsTerminalLaunch: false,
    isDesktopClient: true,
    desktopInstallerId: "codex",
    featured: true,
    toolName: "codex",
    configPathHint: "~/.codex/config.toml",
  },
  {
    id: "openclaw",
    name: "OpenClaw",
    shortName: "OpenClaw",
    tagline: "本地 AI 助手与自动化工作流引擎，高频任务与多模型协作首选",
    protocol: "OpenAI 兼容",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote: "推荐配合高性价比分组用于自动化与日常助理任务",
    recommendedGroups: [
      "ChatGPT【企业】pro",
      "deepseek",
      "deepseek科研",
      "MiniMax科研分组",
    ],
    defaultModel: "gpt-6.2-sol",
    suggestedModels: [
      "gpt-6.2-sol",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "claude-sonnet-5-5",
      "kimi-k3.1-pro",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    toolName: "openclaw",
    configPathHint: "~/.openclaw/openclaw.json",
  },
  {
    id: "gemini",
    name: "Gemini",
    shortName: "Gemini",
    tagline: "Google 多模态与代码助手，支持原生直连与本地路由接管",
    protocol: "Gemini 原生",
    endpoint: ZHUDONG_SITE_ORIGIN,
    endpointNote:
      "填写根域名（GOOGLE_GEMINI_BASE_URL），支持本地代理路由与一键切回官方登录",
    recommendedGroups: ["default", "ChatGPTpro", "deepseek"],
    defaultModel: "gemini-2.5-pro",
    suggestedModels: [
      "gemini-2.5-pro",
      "gemini-2.5-flash",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
    ],
    supportsOfficialSwitch: true,
    supportsLocalProxy: true,
    supportsTerminalLaunch: false,
    toolName: "gemini",
    configPathHint: "~/.gemini/settings.json",
  },
  {
    id: "kimi",
    name: "Kimi Code 桌面端",
    shortName: "Kimi Code",
    tagline:
      "Moonshot 官方桌面端智能编程助手，高稳 kimi-k3 线路，超长上下文稳定输出",
    protocol: "OpenAI 兼容",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote: "推荐绑定高稳kimi-k3分组调用 kimi-k3.1-pro / kimi-k3",
    recommendedGroups: ["高稳kimi-k3", "deepseek"],
    defaultModel: "kimi-k3.1-pro",
    suggestedModels: [
      "kimi-k3.1-pro",
      "kimi-k3",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    isDesktopClient: true,
    desktopInstallerId: "kimi",
    toolName: "kimi",
    configPathHint: "~/.kimi-code/config.toml",
  },
  {
    id: "hermes",
    name: "Hermes",
    shortName: "Hermes",
    tagline: "多步骤工具代理与记忆工作台，支持多厂商模型自由切换",
    protocol: "OpenAI 兼容",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote: "自动写入 ~/.hermes/config.yaml，重启客户端即可生效",
    recommendedGroups: [
      "ChatGPT【企业】pro",
      "deepseek",
      "Claude Code官方纯血max-可外接",
    ],
    defaultModel: "gpt-6.2-sol",
    suggestedModels: [
      "gpt-6.2-sol",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "claude-sonnet-5-5",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    toolName: "hermes",
    configPathHint: "~/.hermes/config.yaml",
  },
  {
    id: "pi",
    name: "Pi",
    shortName: "Pi",
    tagline: "极简高效的智能编码助手，支持 Anthropic 与 OpenAI 双模式",
    protocol: "双协议",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote:
      "默认 OpenAI 兼容走 /v1，也可在专家模式切换 Anthropic 原生通道",
    recommendedGroups: [
      "Claude Code官方纯血max-可外接",
      "deepseek",
      "ChatGPT【企业】pro",
    ],
    defaultModel: "claude-sonnet-5-5",
    suggestedModels: [
      "claude-sonnet-5-5",
      "claude-opus-5-5",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    toolName: "pi",
    configPathHint: "~/.pi/agent",
  },
  {
    id: "omp",
    name: "Oh My Pi",
    shortName: "Oh My Pi",
    tagline: "Pi 社区增强版，内置丰富自动化工作流与插件扩展",
    protocol: "双协议",
    endpoint: ZHUDONG_OPENAI_BASE,
    endpointNote: "默认 OpenAI 兼容走 /v1，与 Pi 共享同类工作流配置，一键生效",
    recommendedGroups: [
      "Claude Code官方纯血max-可外接",
      "deepseek",
      "ChatGPT【企业】pro",
    ],
    defaultModel: "claude-sonnet-5-5",
    suggestedModels: [
      "claude-sonnet-5-5",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
      "gpt-6.2-sol",
      "诛冬",
    ],
    supportsOfficialSwitch: false,
    supportsLocalProxy: false,
    supportsTerminalLaunch: false,
    toolName: "omp",
    configPathHint: "~/.omp/agent",
  },
] as const;

export const ZHUDONG_APP_MAP: Partial<
  Record<ZhudongManagedAppId, ZhudongAppSpec>
> = Object.fromEntries(ZHUDONG_APPS.map((app) => [app.id, app]));

export interface ModelClassificationMeta {
  inputModalities?: readonly string[] | null;
  outputModalities?: readonly string[] | null;
  modelCategory?: string | null;
  isChatModel?: boolean | null;
}

export interface GroupModelCandidate extends ModelClassificationMeta {
  id: string;
  groups: readonly string[];
}

export interface LiveGroupRecommendationCandidate {
  name: string;
  platform?: string | null;
  billingType?: string | null;
  subscriptionType?: string | null;
  isSubscription?: boolean | null;
  usable?: boolean | null;
  models?: readonly GroupModelCandidate[] | null;
}

interface TokenModelLimitsLike {
  modelLimitsEnabled?: boolean;
  modelLimits?: string | null;
  modelLimitsList?: readonly string[] | null;
}

const VALID_NON_CHAT_CATEGORIES = new Set<ZhudongModelCategory>([
  "audio",
  "image",
  "video",
  "embedding",
  "rerank",
  "tool",
]);

const AUDIO_MODEL_PATTERN =
  /(?:^|[-_/.:])(?:asr|tts|whisper|speech|transcribe|realtime|audio-preview|cosyvoice|paraformer|sensevoice)(?:$|[-_/.:])|^gpt-(?:audio|realtime|tts|transcribe)/i;
const IMAGE_MODEL_PATTERN =
  /(?:^|[-_/.:])(?:gpt-image|dall-e|imagen|midjourney|flux|ideogram|recraft|kolors|cogview|seedream|sdxl|stable-diffusion|image-gen)(?:$|[-_/.:])|^gpt-image/i;
const VIDEO_MODEL_PATTERN =
  /(?:^|[-_/.:])(?:sora|veo|kling|seedance|cogvideo|hailuo-video|video)(?:$|[-_/.:])/i;
const EMBEDDING_MODEL_PATTERN =
  /(?:^|[-_/.:])(?:text-embedding|embedding|embeddings|bge-m3|bge-large|bge-base|bge-small|m3e)(?:$|[-_/.:])|^text-embedding/i;
const RERANK_MODEL_PATTERN = /(?:^|[-_/.:])(?:rerank|reranker)(?:$|[-_/.:])/i;
const TOOL_MODEL_PATTERN =
  /(?:^|[-_/.:])(?:tools?-[a-z0-9]+|ocr|fetch|search|moderation)(?:$|[-_/.:])|^deepseek-tools-/i;
const NON_CHAT_GROUP_NAME_PATTERN =
  /生图|绘画|出图|画图|语音|视频生成|向量|重排|\b(?:image|audio|tts|asr|video|embedding|rerank)\b/i;

/**
 * 将模型按能力分类（与 Rust 后端 `classify_model_category` 保持一致优先级）：
 * `audio` -> `image` -> `video` -> `embedding` -> `rerank` -> `tool` -> `chat`。
 * 同时结合 Sub2API `model-plaza` 下发的 `outputModalities`（非 `text` 输出自动归为非对话类）
 * 与模型命名规则，确保 `deepseek-tools-*` / `gpt-image-*` / 未来新增工具与媒体模型绝不混入对话编程客户端下拉框。
 */
export function classifyZhudongModel(
  modelId: string,
  meta?: ModelClassificationMeta | null,
): ZhudongModelCategory {
  const trimmed = modelId.trim();
  const explicit = meta?.modelCategory?.trim().toLowerCase() as
    | ZhudongModelCategory
    | undefined;
  if (explicit && VALID_NON_CHAT_CATEGORIES.has(explicit)) {
    return explicit;
  }

  if (trimmed) {
    if (AUDIO_MODEL_PATTERN.test(trimmed)) return "audio";
    if (IMAGE_MODEL_PATTERN.test(trimmed)) return "image";
    if (VIDEO_MODEL_PATTERN.test(trimmed)) return "video";
    if (EMBEDDING_MODEL_PATTERN.test(trimmed)) return "embedding";
    if (RERANK_MODEL_PATTERN.test(trimmed)) return "rerank";
    if (TOOL_MODEL_PATTERN.test(trimmed)) return "tool";
  }

  const outMods = (meta?.outputModalities ?? [])
    .map((m) => m.trim().toLowerCase())
    .filter(Boolean);
  if (outMods.length > 0 && !outMods.includes("text")) {
    if (outMods.some((m) => m.includes("audio") || m.includes("speech"))) {
      return "audio";
    }
    if (outMods.some((m) => m.includes("image"))) {
      return "image";
    }
    if (outMods.some((m) => m.includes("video"))) {
      return "video";
    }
    if (outMods.some((m) => m.includes("embed") || m.includes("vector"))) {
      return "embedding";
    }
    return "tool";
  }

  if (meta?.isChatModel === false) {
    return "tool";
  }

  return "chat";
}

export function isChatCapableModel(
  modelId: string,
  meta?: ModelClassificationMeta | null,
): boolean {
  return classifyZhudongModel(modelId, meta) === "chat";
}

export interface ModelCategoryDisplayMeta {
  category: ZhudongModelCategory;
  label: string;
  filterBucket: "chat" | "image" | "tool";
  isChat: boolean;
}

export function getModelCategoryMeta(
  category: ZhudongModelCategory,
): ModelCategoryDisplayMeta {
  switch (category) {
    case "image":
      return {
        category,
        label: "生图",
        filterBucket: "image",
        isChat: false,
      };
    case "video":
      return {
        category,
        label: "视频",
        filterBucket: "image",
        isChat: false,
      };
    case "audio":
      return {
        category,
        label: "语音",
        filterBucket: "tool",
        isChat: false,
      };
    case "embedding":
      return {
        category,
        label: "向量",
        filterBucket: "tool",
        isChat: false,
      };
    case "rerank":
      return {
        category,
        label: "重排",
        filterBucket: "tool",
        isChat: false,
      };
    case "tool":
      return {
        category,
        label: "工具能力",
        filterBucket: "tool",
        isChat: false,
      };
    case "chat":
    default:
      return {
        category: "chat",
        label: "对话编程",
        filterBucket: "chat",
        isChat: true,
      };
  }
}

interface ParsedModelSortInfo {
  family: string;
  major: number;
  minor: number;
  tierScore: number;
  isLightweightOrAbliterated: boolean;
}

function parseModelSortInfo(modelId: string): ParsedModelSortInfo {
  const raw = modelId.trim();
  const lower = raw.toLowerCase();

  let family = "";
  let major = 0;
  let minor = 0;

  if (raw.includes("诛冬")) {
    family = "zhudong";
  } else if (lower.startsWith("claude")) {
    family = "claude";
    const m = /(?:^|[-_])(\d+)(?:[.-](\d+))?(?=$|[-_])/.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.startsWith("gpt")) {
    family = "gpt";
    const m = /^gpt[-_]?(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (/^o(\d+)(?:$|[-_.])/.test(lower)) {
    family = "openai-o";
    const m = /^o(\d+)(?:\.(\d+))?/.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.includes("deepseek")) {
    family = "deepseek";
    const m = /deepseek[-_]?[vr]?(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.includes("glm")) {
    family = "glm";
    const m = /glm[-_]?(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.includes("kimi") || lower.includes("moonshot")) {
    family = "kimi";
    const m = /(?:kimi[-_]?k?|moonshot[-_]?v?)(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.includes("minimax")) {
    family = "minimax";
    const m = /minimax[-_]?m?(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.startsWith("gemini")) {
    family = "gemini";
    const m = /gemini[-_]?(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.startsWith("qwen")) {
    family = "qwen";
    const m = /qwen[-_]?(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else if (lower.startsWith("grok")) {
    family = "grok";
    const m = /grok[-_]?(\d+)(?:\.(\d+))?/i.exec(lower);
    if (m) {
      major = Number.parseInt(m[1], 10) || 0;
      minor = m[2] ? Number.parseInt(m[2], 10) || 0 : 0;
    }
  } else {
    const generic = /(\d+)(?:\.(\d+))?/.exec(lower);
    if (generic) {
      major = Number.parseInt(generic[1], 10) || 0;
      minor = generic[2] ? Number.parseInt(generic[2], 10) || 0 : 0;
    }
  }

  let tierScore = 34;
  let isLightweightOrAbliterated = false;

  if (/(?:^|[-_])(sonnet|astra)(?:$|[-_])/.test(lower)) {
    tierScore = 50;
  } else if (
    /(?:^|[-_])(opus|pro|max|ultra|coder|reasoner)(?:$|[-_])/.test(lower)
  ) {
    tierScore = 46;
  } else if (/(?:^|[-_])(sol|plus|flagship)(?:$|[-_])/.test(lower)) {
    tierScore = 42;
  } else if (/(?:^|[-_])(fable)(?:$|[-_])/.test(lower)) {
    tierScore = 38;
  } else if (/(?:^|[-_])(flash|fast|turbo)(?:$|[-_])/.test(lower)) {
    tierScore = 30;
  } else if (
    /(?:^|[-_])(haiku|mini|lite|nano|small|terra)(?:$|[-_])/.test(lower)
  ) {
    tierScore = 20;
    isLightweightOrAbliterated = true;
  }

  if (/(?:^|[-_])abliterated(?:$|[-_])/.test(lower)) {
    tierScore -= 8;
    isLightweightOrAbliterated = true;
  }

  return { family, major, minor, tierScore, isLightweightOrAbliterated };
}

function compareVersionDesc(
  a: Pick<ParsedModelSortInfo, "major" | "minor">,
  b: Pick<ParsedModelSortInfo, "major" | "minor">,
): number {
  if (a.major !== b.major) return b.major - a.major;
  return b.minor - a.minor;
}

function isStrictlyNewerVersion(
  candidate: Pick<ParsedModelSortInfo, "major" | "minor">,
  baseline: Pick<ParsedModelSortInfo, "major" | "minor">,
): boolean {
  if (candidate.major !== baseline.major) {
    return candidate.major > baseline.major;
  }
  return candidate.minor > baseline.minor;
}

function parseTokenModelLimits(
  token?: TokenModelLimitsLike | null,
): string[] | null {
  if (!token?.modelLimitsEnabled) return null;
  const parsed: string[] = [];
  const seen = new Set<string>();
  const push = (part: string) => {
    const id = part.trim();
    if (id && !seen.has(id)) {
      seen.add(id);
      parsed.push(id);
    }
  };
  if (
    Array.isArray(token.modelLimitsList) &&
    token.modelLimitsList.length > 0
  ) {
    for (const part of token.modelLimitsList) {
      push(part);
    }
  } else {
    const raw = token.modelLimits?.trim();
    if (raw) {
      for (const part of raw.split(/[,，\s]+/)) {
        push(part);
      }
    }
  }
  return parsed.length > 0 ? parsed : null;
}

function prioritizeAppModelsWithin(
  candidates: readonly string[],
  app: Pick<ZhudongAppSpec, "defaultModel" | "suggestedModels">,
): string[] {
  const uniqueCandidates: string[] = [];
  const seenCandidates = new Set<string>();
  for (const raw of candidates) {
    const id = raw.trim();
    if (id && !seenCandidates.has(id)) {
      seenCandidates.add(id);
      uniqueCandidates.push(id);
    }
  }
  if (uniqueCandidates.length <= 1) return uniqueCandidates;

  const curatedList: string[] = [];
  const curatedRank = new Map<string, number>();
  const curatedMaxVersionByFamily = new Map<
    string,
    { major: number; minor: number }
  >();
  const appFamilies = new Set<string>();

  const registerCurated = (raw: string) => {
    const id = raw.trim();
    if (!id) return;
    if (!curatedRank.has(id)) {
      curatedRank.set(id, curatedList.length);
      curatedList.push(id);
    }
    const info = parseModelSortInfo(id);
    if (info.family) {
      appFamilies.add(info.family);
      const prev = curatedMaxVersionByFamily.get(info.family);
      if (!prev || isStrictlyNewerVersion(info, prev)) {
        curatedMaxVersionByFamily.set(info.family, {
          major: info.major,
          minor: info.minor,
        });
      }
    }
  };

  registerCurated(app.defaultModel);
  for (const id of app.suggestedModels) {
    registerCurated(id);
  }

  const primaryFamily = parseModelSortInfo(app.defaultModel).family;
  const infoById = new Map<string, ParsedModelSortInfo>();
  for (const id of uniqueCandidates) {
    infoById.set(id, parseModelSortInfo(id));
  }

  // Bucket 0: Brand-new future versions strictly newer than app's curated version for that family
  //           (e.g. deepseek-v5-pro > deepseek-v4.1-flash, gpt-6.4-astra > gpt-6.3-astra, claude-sonnet-6 > claude-sonnet-5-5, glm-5.5 > glm-5.4)
  // Bucket 1: Exact curated defaultModel / suggestedModels matches in app's curated preference order
  // Bucket 2: Other live chat models matching app's families (version desc -> tier desc)
  // Bucket 3: Remaining live chat models from other families (version desc -> tier desc)
  const bucketOf = (id: string): number => {
    const info = infoById.get(id)!;
    if (
      !curatedRank.has(id) &&
      info.family &&
      !info.isLightweightOrAbliterated
    ) {
      const baseline = curatedMaxVersionByFamily.get(info.family);
      if (baseline && isStrictlyNewerVersion(info, baseline)) {
        return 0;
      }
    }
    if (curatedRank.has(id)) return 1;
    if (info.family && appFamilies.has(info.family)) return 2;
    return 3;
  };

  const originalIndex = new Map(uniqueCandidates.map((id, idx) => [id, idx]));
  const familyFirstIndex = new Map<string, number>();
  for (let i = 0; i < uniqueCandidates.length; i++) {
    const fam = infoById.get(uniqueCandidates[i])!.family || `__other_${i}`;
    if (!familyFirstIndex.has(fam)) {
      familyFirstIndex.set(fam, i);
    }
  }

  return [...uniqueCandidates].sort((a, b) => {
    const ba = bucketOf(a);
    const bb = bucketOf(b);
    if (ba !== bb) return ba - bb;

    if (ba === 1) {
      return (curatedRank.get(a) ?? 9999) - (curatedRank.get(b) ?? 9999);
    }

    const ia = infoById.get(a)!;
    const ib = infoById.get(b)!;

    if (primaryFamily) {
      const aPrimary = ia.family === primaryFamily ? 0 : 1;
      const bPrimary = ib.family === primaryFamily ? 0 : 1;
      if (aPrimary !== bPrimary) return aPrimary - bPrimary;
    }

    // Keep distinct model families in server-first-seen order instead of comparing
    // unrelated vendor version numbers (e.g. glm-5.3 vs qwen4 vs kimi-k3.1 vs gemini-2.5).
    const fa =
      familyFirstIndex.get(
        ia.family || `__other_${originalIndex.get(a) ?? 0}`,
      ) ?? 0;
    const fb =
      familyFirstIndex.get(
        ib.family || `__other_${originalIndex.get(b) ?? 0}`,
      ) ?? 0;
    if (fa !== fb) return fa - fb;

    const verCmp = compareVersionDesc(ia, ib);
    if (verCmp !== 0) return verCmp;

    if (ia.tierScore !== ib.tierScore) return ib.tierScore - ia.tierScore;

    return (originalIndex.get(a) ?? 0) - (originalIndex.get(b) ?? 0);
  });
}

export interface GroupModelResolution {
  /** 严格可用的对话/编程模型列表（所属分组可用对话模型 ∩ 令牌白名单），绝不泄露跨分组或非对话模型 */
  options: string[];
  /** 所属分组本身支持的全部对话/编程模型（已过滤非对话工具/生图模型，未套用令牌白名单前） */
  groupModels: string[];
  /** 所属分组中被过滤的非对话/工具/生图模型（如 deepseek-tools-asr、gpt-image-*） */
  filteredNonChatModels: string[];
  /** 分组内所有模型均为生图/工具/语音等非对话模型，不适用于对话编程客户端 */
  isNonChatOnlyGroup: boolean;
  /** 令牌启用的模型白名单（未启用或为空时为 null） */
  tokenLimits: string[] | null;
  /** 令牌白名单与所属分组可用对话模型零交集（分组有可用对话模型，但令牌白名单全部落在该分组之外） */
  hasModelLimitsConflict: boolean;
  /** 令牌白名单中不属于当前分组可用对话模型的无效模型（含完全冲突或部分越界） */
  invalidTokenLimits: string[];
}

/**
 * 严格按令牌所在分组（及令牌自身模型白名单）解析可选对话/编程模型列表与冲突诊断：
 * - 自动过滤非对话/工具/生图/语音/向量模型（`deepseek-tools-*`、`gpt-image-*`、非 `text` 输出模态等）；
 * - 若分组仅含非对话模型（如 `GPT生图`），返回空 `options` 并标记 `isNonChatOnlyGroup = true`；
 * - 分组有匹配对话模型时，绝不混入其他分组或应用通用推荐模型，且支持未来新版本模型自动置顶排序；
 * - 令牌启用 `modelLimitsEnabled` 时，严格取「分组可用对话模型 ∩ 令牌白名单」，交集为空时返回空数组并标记 `hasModelLimitsConflict = true`；
 * - 实时目录（`live` 或 `public_meta`）确认某专属分组当前无任何可用模型时，返回空数组，绝不复活离线兜底模型。
 */
export function inspectGroupModelOptions(params: {
  app: Pick<ZhudongAppSpec, "defaultModel" | "suggestedModels">;
  group?: string | null;
  token?: TokenModelLimitsLike | null;
  hasLivePricing: boolean;
  liveModels?: readonly GroupModelCandidate[] | null;
  fallbackModels?: readonly GroupModelCandidate[];
}): GroupModelResolution {
  const {
    app,
    group,
    token,
    hasLivePricing,
    liveModels,
    fallbackModels = ZHUDONG_FALLBACK_MODELS,
  } = params;

  const trimmedGroup = group?.trim() || "";
  const tokenLimits = parseTokenModelLimits(token);

  const liveMetaById = new Map<string, GroupModelCandidate>();
  for (const m of liveModels ?? []) {
    if (m.id && !liveMetaById.has(m.id)) {
      liveMetaById.set(m.id, m);
    }
  }

  const collectGroupCandidates = (
    sources: readonly (readonly GroupModelCandidate[] | null | undefined)[],
  ): GroupModelCandidate[] => {
    if (!trimmedGroup) return [];
    const matched: GroupModelCandidate[] = [];
    const seen = new Set<string>();
    for (const source of sources) {
      if (!source) continue;
      for (const m of source) {
        if (
          m.id &&
          m.groups.some((g) => g.trim() === trimmedGroup) &&
          !seen.has(m.id)
        ) {
          seen.add(m.id);
          matched.push(m);
        }
      }
    }
    return matched;
  };

  const resolveWithinGroup = (
    rawCandidates: readonly GroupModelCandidate[],
  ): GroupModelResolution => {
    const chatIds: string[] = [];
    const filteredNonChatModels: string[] = [];
    for (const candidate of rawCandidates) {
      if (isChatCapableModel(candidate.id, candidate)) {
        chatIds.push(candidate.id);
      } else {
        filteredNonChatModels.push(candidate.id);
      }
    }

    if (chatIds.length === 0 && filteredNonChatModels.length > 0) {
      return {
        options: [],
        groupModels: [],
        filteredNonChatModels,
        isNonChatOnlyGroup: true,
        tokenLimits,
        hasModelLimitsConflict: false,
        invalidTokenLimits: tokenLimits ? [...tokenLimits] : [],
      };
    }

    const groupModels = prioritizeAppModelsWithin(chatIds, app);
    if (!tokenLimits) {
      return {
        options: groupModels,
        groupModels,
        filteredNonChatModels,
        isNonChatOnlyGroup: false,
        tokenLimits: null,
        hasModelLimitsConflict: false,
        invalidTokenLimits: [],
      };
    }
    const groupSet = new Set(groupModels);
    const limitSet = new Set(tokenLimits);
    const intersected = groupModels.filter((id) => limitSet.has(id));
    const invalidTokenLimits = tokenLimits.filter((id) => !groupSet.has(id));
    return {
      options: intersected,
      groupModels,
      filteredNonChatModels,
      isNonChatOnlyGroup: false,
      tokenLimits,
      hasModelLimitsConflict: intersected.length === 0,
      invalidTokenLimits,
    };
  };

  const resolveTokenLimitsOnly = (
    limits: readonly string[],
  ): GroupModelResolution => {
    const chatLimits: string[] = [];
    const filteredNonChatModels: string[] = [];
    for (const id of limits) {
      const meta = liveMetaById.get(id);
      if (isChatCapableModel(id, meta)) {
        chatLimits.push(id);
      } else {
        filteredNonChatModels.push(id);
      }
    }
    if (chatLimits.length === 0 && filteredNonChatModels.length > 0) {
      return {
        options: [],
        groupModels: [],
        filteredNonChatModels,
        isNonChatOnlyGroup: true,
        tokenLimits: [...limits],
        hasModelLimitsConflict: false,
        invalidTokenLimits: [...filteredNonChatModels],
      };
    }
    return {
      options: prioritizeAppModelsWithin(chatLimits, app),
      groupModels: [],
      filteredNonChatModels,
      isNonChatOnlyGroup: false,
      tokenLimits: [...limits],
      hasModelLimitsConflict: false,
      invalidTokenLimits: filteredNonChatModels,
    };
  };

  if (hasLivePricing && liveModels) {
    const groupMatched = collectGroupCandidates([liveModels]);
    if (groupMatched.length > 0) {
      return resolveWithinGroup(groupMatched);
    }

    if (trimmedGroup !== "") {
      return {
        options: [],
        groupModels: [],
        filteredNonChatModels: [],
        isNonChatOnlyGroup: false,
        tokenLimits,
        hasModelLimitsConflict: false,
        invalidTokenLimits: tokenLimits ? [...tokenLimits] : [],
      };
    }

    if (tokenLimits) {
      return resolveTokenLimitsOnly(tokenLimits);
    }

    const liveChatModels: GroupModelCandidate[] = [];
    const filteredNonChatModels: string[] = [];
    for (const m of liveModels) {
      if (!m.id) continue;
      if (isChatCapableModel(m.id, m)) {
        liveChatModels.push(m);
      } else {
        filteredNonChatModels.push(m.id);
      }
    }

    if (liveChatModels.length === 0 && filteredNonChatModels.length > 0) {
      return {
        options: [],
        groupModels: [],
        filteredNonChatModels,
        isNonChatOnlyGroup: true,
        tokenLimits: null,
        hasModelLimitsConflict: false,
        invalidTokenLimits: [],
      };
    }

    const liveChatIds = new Set(liveChatModels.map((m) => m.id));
    const fallback: string[] = [];
    const seen = new Set<string>();
    const pushUnique = (id: string) => {
      if (id && !seen.has(id)) {
        seen.add(id);
        fallback.push(id);
      }
    };
    for (const id of app.suggestedModels) {
      if (liveChatIds.has(id)) pushUnique(id);
    }
    if (fallback.length === 0) {
      for (const m of liveChatModels.slice(0, 20)) {
        pushUnique(m.id);
      }
    }
    if (fallback.length === 0) {
      for (const id of app.suggestedModels) {
        if (isChatCapableModel(id)) pushUnique(id);
      }
    }
    return {
      options: prioritizeAppModelsWithin(fallback, app),
      groupModels: [],
      filteredNonChatModels,
      isNonChatOnlyGroup: false,
      tokenLimits: null,
      hasModelLimitsConflict: false,
      invalidTokenLimits: [],
    };
  }

  const offlineMatched = collectGroupCandidates([liveModels, fallbackModels]);
  if (offlineMatched.length > 0) {
    return resolveWithinGroup(offlineMatched);
  }

  if (tokenLimits) {
    return resolveTokenLimitsOnly(tokenLimits);
  }

  return {
    options: prioritizeAppModelsWithin(
      [app.defaultModel, ...app.suggestedModels].filter((id) =>
        isChatCapableModel(id),
      ),
      app,
    ),
    groupModels: [],
    filteredNonChatModels: [],
    isNonChatOnlyGroup: false,
    tokenLimits: null,
    hasModelLimitsConflict: false,
    invalidTokenLimits: [],
  };
}

/**
 * 严格按令牌所在分组（及令牌自身模型白名单）解析可选模型列表（与 `inspectGroupModelOptions` 共用单一真源）。
 */
export function resolveGroupModelOptions(params: {
  app: Pick<ZhudongAppSpec, "defaultModel" | "suggestedModels">;
  group?: string | null;
  token?: TokenModelLimitsLike | null;
  hasLivePricing: boolean;
  liveModels?: readonly GroupModelCandidate[] | null;
  fallbackModels?: readonly GroupModelCandidate[];
}): string[] {
  return inspectGroupModelOptions(params).options;
}

function isGroupPureNonChat(group: LiveGroupRecommendationCandidate): boolean {
  const models = group.models ?? [];
  if (models.length > 0) {
    return models.every((m) => !isChatCapableModel(m.id, m));
  }
  return NON_CHAT_GROUP_NAME_PATTERN.test(group.name.trim());
}

function matchesAppDynamically(
  app: Pick<ZhudongAppSpec, "id" | "protocol">,
  group: LiveGroupRecommendationCandidate,
): boolean {
  const name = group.name.trim();
  const platform = (group.platform ?? "").trim().toLowerCase();
  const chatModels = (group.models ?? []).filter((m) =>
    isChatCapableModel(m.id, m),
  );
  const hasModels = chatModels.length > 0;

  if (app.id === "claude" || app.id === "claude-desktop") {
    if (hasModels) {
      return chatModels.some((m) =>
        m.id.trim().toLowerCase().startsWith("claude"),
      );
    }
    return platform.includes("anthropic") || /claude/i.test(name);
  }

  if (app.id === "codex") {
    if (hasModels) {
      return chatModels.some((m) => isOpenAiResponsesModel(m.id));
    }
    return (
      (platform.includes("openai") && /gpt|chatgpt|openai|codex/i.test(name)) ||
      /gpt|chatgpt|codex/i.test(name)
    );
  }

  if (app.id === "dsh" || app.id === "dsh-desktop") {
    if (hasModels) {
      return chatModels.some((m) => {
        const lower = m.id.trim().toLowerCase();
        return lower.includes("deepseek") || m.id.includes("诛冬");
      });
    }
    return platform.includes("deepseek") || /deepseek|无审查|诛冬/i.test(name);
  }

  if (app.id === "kimi") {
    if (hasModels) {
      return chatModels.some((m) => {
        const lower = m.id.trim().toLowerCase();
        return lower.includes("kimi") || lower.includes("moonshot");
      });
    }
    return (
      platform.includes("kimi") ||
      platform.includes("moonshot") ||
      /kimi|moonshot/i.test(name)
    );
  }

  if (app.id === "gemini") {
    if (hasModels) {
      return chatModels.some((m) =>
        m.id.trim().toLowerCase().startsWith("gemini"),
      );
    }
    return (
      platform.includes("gemini") ||
      platform.includes("google") ||
      /gemini/i.test(name)
    );
  }

  // OpenAI 兼容 / 双协议通用客户端（WorkBuddy、OpenCode、OpenClaw、Hermes、Pi、Oh My Pi）
  // 兼容站内所有可用对话分组（自动排除纯生图/工具分组）
  return true;
}

/**
 * 动态解析应用推荐分组：
 * - 在线目录生效时，先保留 `app.recommendedGroups` 中仍在站内上架且支持对话的分组（维持精选顺序）；
 * - 再自动追加站内新增或改名且协议/模型兼容的对话分组（按常规分组优先、订阅专属组其次），始终排除 `GPT生图` 等纯非对话分组；
 * - 离线无目录时回退到静态 `app.recommendedGroups`。
 */
export function resolveAppRecommendedGroups(params: {
  app: Pick<ZhudongAppSpec, "id" | "protocol" | "recommendedGroups">;
  liveGroups?: readonly LiveGroupRecommendationCandidate[] | null;
  hasLiveGroups: boolean;
}): string[] {
  const { app, liveGroups, hasLiveGroups } = params;
  if (!hasLiveGroups || !liveGroups || liveGroups.length === 0) {
    return [...app.recommendedGroups];
  }

  const usableLive = liveGroups.filter(
    (g) => Boolean(g.name?.trim()) && g.usable !== false,
  );
  const chatLive = usableLive.filter((g) => !isGroupPureNonChat(g));
  const chatByName = new Map(chatLive.map((g) => [g.name.trim(), g]));

  const result: string[] = [];
  const seen = new Set<string>();
  const push = (name: string) => {
    const trimmed = name.trim();
    if (trimmed && !seen.has(trimmed)) {
      seen.add(trimmed);
      result.push(trimmed);
    }
  };

  // 1. Curated order first (only if still present and chat-capable on live server)
  for (const curated of app.recommendedGroups) {
    if (chatByName.has(curated.trim())) {
      push(curated);
    }
  }

  // 2. Dynamically append any newly added / renamed compatible chat groups
  //    (standard pay-as-you-go groups before subscription-only groups)
  const dynamicStandard: string[] = [];
  const dynamicSubscription: string[] = [];
  for (const g of chatLive) {
    const trimmed = g.name.trim();
    if (seen.has(trimmed)) continue;
    if (!matchesAppDynamically(app, g)) continue;
    if (isSubscriptionGroup(g)) {
      dynamicSubscription.push(trimmed);
    } else {
      dynamicStandard.push(trimmed);
    }
  }
  for (const name of dynamicStandard) push(name);
  for (const name of dynamicSubscription) push(name);

  return result;
}

export interface FallbackGroupCatalogItem {
  groupId?: number;
  name: string;
  ratioText: string;
  numericRatio: number;
  note: string;
  highlight: boolean;
  category: "Claude" | "OpenAI" | "DeepSeek" | "国产模型" | "绘画" | "科研";
}

export const ZHUDONG_FALLBACK_GROUPS: readonly FallbackGroupCatalogItem[] = [
  {
    groupId: 7,
    name: "Claude Code官方纯血max-可外接",
    ratioText: "1.38x",
    numericRatio: 1.38,
    note: "官方满血号池，支持1M上下文，95%缓存，微注防封提示词，可外接",
    highlight: true,
    category: "Claude",
  },
  {
    groupId: 6,
    name: "Claude Kiro 正价满智商",
    ratioText: "0.32x",
    numericRatio: 0.32,
    note: "KIRO官号号池，智商在线，满血缓存85%左右",
    highlight: false,
    category: "Claude",
  },
  {
    groupId: 16,
    name: "Claude Kiro 科研",
    ratioText: "0.66x",
    numericRatio: 0.66,
    note: "KIRO官号号池，智商在线 科研",
    highlight: false,
    category: "Claude",
  },
  {
    groupId: 4,
    name: "GPT Ultra Fast",
    ratioText: "0.22x",
    numericRatio: 0.22,
    note: "原生不降智，禁止蒸馏，缓存95；默认Ultra Fast（免费）",
    highlight: true,
    category: "OpenAI",
  },
  {
    groupId: 3,
    name: "ChatGPT【企业】pro",
    ratioText: "0.20x",
    numericRatio: 0.2,
    note: "ChatGPT 企业线路，全模型不降智",
    highlight: false,
    category: "OpenAI",
  },
  {
    groupId: 5,
    name: "ChatGPTpro",
    ratioText: "0.16x",
    numericRatio: 0.16,
    note: "高性价比 ChatGPT Pro 线路，全模型不降智",
    highlight: false,
    category: "OpenAI",
  },
  {
    groupId: 11,
    name: "GPT生图",
    ratioText: "按次计费",
    numericRatio: 1.0,
    note: "单张0.05-0.07元，支持 gpt-image-2 / 2.5 / 2.6 系列",
    highlight: false,
    category: "绘画",
  },
  {
    groupId: 2,
    name: "deepseek",
    ratioText: "0.12x",
    numericRatio: 0.12,
    note: "支持ds全模型，等同于官key，日常95+缓存",
    highlight: true,
    category: "DeepSeek",
  },
  {
    groupId: 14,
    name: "deepseek科研",
    ratioText: "0.18x",
    numericRatio: 0.18,
    note: "激活词：猪猪侠，自带科研功能",
    highlight: false,
    category: "DeepSeek",
  },
  {
    groupId: 12,
    name: "deepseek官key",
    ratioText: "0.70x 高峰 / 0.35x 低谷",
    numericRatio: 0.7,
    note: "官方原生key，低谷0.35倍率 高峰0.7倍率 自动调换倍率",
    highlight: false,
    category: "DeepSeek",
  },
  {
    groupId: 17,
    name: "无审查国模",
    ratioText: "1.00x",
    numericRatio: 1.0,
    note: "FP8 无审查模型，支持 ds/glm/qwen/kimi 无审查专线",
    highlight: false,
    category: "国产模型",
  },
  {
    groupId: 13,
    name: "MiniMax科研分组",
    ratioText: "0.18x",
    numericRatio: 0.18,
    note: "MiniMax-M4 自带科研，低倍率高性价比",
    highlight: true,
    category: "国产模型",
  },
  {
    groupId: 8,
    name: "高稳kimi-k3",
    ratioText: "0.12x",
    numericRatio: 0.12,
    note: "支持 kimi-k3 / kimi-k3.1-pro，正常缓存",
    highlight: false,
    category: "国产模型",
  },
  {
    groupId: 9,
    name: "GLM",
    ratioText: "0.12x",
    numericRatio: 0.12,
    note: "支持 glm-5.4 / glm-5.3 / glm-5.2 / glm-5.3-flash，正常缓存",
    highlight: false,
    category: "国产模型",
  },
  {
    groupId: 15,
    name: "诛冬重型科研",
    ratioText: "按次 ¥0.005",
    numericRatio: 1.0,
    note: "单次调用0.005，激活词诛冬，专属科研模型",
    highlight: true,
    category: "科研",
  },
  {
    name: "deepseek不限量科研卡专属",
    ratioText: "套餐计费",
    numericRatio: 0,
    note: "配合 DeepSeek 不限量科研订阅卡使用",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek不限量卡专属",
    ratioText: "套餐计费",
    numericRatio: 0,
    note: "配合 DeepSeek 不限量订阅卡使用",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek低速高并发不限量科研卡专属",
    ratioText: "套餐计费",
    numericRatio: 0,
    note: "配合 DeepSeek 低速高并发不限量科研订阅卡使用",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek低速高并发不限量卡专属",
    ratioText: "套餐计费",
    numericRatio: 0,
    note: "配合 DeepSeek 低速高并发不限量订阅卡使用",
    highlight: false,
    category: "DeepSeek",
  },
] as const;

export interface FallbackModelCatalogItem {
  id: string;
  vendor:
    | "Anthropic"
    | "OpenAI"
    | "DeepSeek"
    | "智谱 GLM"
    | "Moonshot Kimi"
    | "MiniMax"
    | "通义千问"
    | "诛冬";
  protocol: string;
  groups: readonly string[];
  billing: "token" | "per_call" | "group";
  inPrice: number;
  outPrice: number;
  cacheReadPrice?: number | null;
  tag: string;
  description?: string;
}

export const ZHUDONG_FALLBACK_MODELS: readonly FallbackModelCatalogItem[] = [
  // Anthropic Claude (15) — 1.0x 基础价（实际计费按所属分组倍率折算）
  {
    id: "claude-opus-5-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "Claude Kiro 科研",
      "default",
    ],
    billing: "token",
    inPrice: 4,
    outPrice: 20,
    cacheReadPrice: 0.2,
    tag: "旗舰",
  },
  {
    id: "claude-sonnet-5-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "Claude Kiro 科研",
      "default",
    ],
    billing: "token",
    inPrice: 2,
    outPrice: 10,
    cacheReadPrice: 0.1,
    tag: "热门",
  },
  {
    id: "claude-sonnet-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "Claude Kiro 科研",
      "default",
    ],
    billing: "token",
    inPrice: 2,
    outPrice: 10,
    cacheReadPrice: 0.2,
    tag: "",
  },
  {
    id: "claude-opus-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "Claude Kiro 科研",
      "default",
    ],
    billing: "token",
    inPrice: 5,
    outPrice: 25,
    cacheReadPrice: 0.5,
    tag: "",
  },
  {
    id: "claude-fable-5-1",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Code官方纯血max-可外接", "Claude Kiro 科研", "default"],
    billing: "token",
    inPrice: 10,
    outPrice: 50,
    cacheReadPrice: 0.25,
    tag: "",
  },
  {
    id: "claude-fable-5-2",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Code官方纯血max-可外接"],
    billing: "token",
    inPrice: 8,
    outPrice: 40,
    cacheReadPrice: 0.2,
    tag: "长文",
  },
  {
    id: "claude-fable-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Code官方纯血max-可外接"],
    billing: "token",
    inPrice: 10,
    outPrice: 50,
    cacheReadPrice: 1,
    tag: "",
  },
  {
    id: "claude-opus-4-8",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "default",
    ],
    billing: "token",
    inPrice: 5,
    outPrice: 25,
    cacheReadPrice: 0.5,
    tag: "",
  },
  {
    id: "claude-opus-4-7",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "default",
    ],
    billing: "token",
    inPrice: 5,
    outPrice: 25,
    cacheReadPrice: 0.5,
    tag: "",
  },
  {
    id: "claude-opus-4-6",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "default",
    ],
    billing: "token",
    inPrice: 5,
    outPrice: 25,
    cacheReadPrice: 0.5,
    tag: "",
  },
  {
    id: "claude-opus-4-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "default",
    ],
    billing: "token",
    inPrice: 5,
    outPrice: 25,
    cacheReadPrice: 0.5,
    tag: "",
  },
  {
    id: "claude-sonnet-4-6",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "default",
    ],
    billing: "token",
    inPrice: 3,
    outPrice: 15,
    cacheReadPrice: 0.3,
    tag: "推荐",
  },
  {
    id: "claude-haiku-5-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "default",
    ],
    billing: "token",
    inPrice: 0.1,
    outPrice: 0.5,
    cacheReadPrice: 0.01,
    tag: "极速",
  },
  {
    id: "claude-haiku-4-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: [
      "Claude Code官方纯血max-可外接",
      "Claude Kiro 正价满智商",
      "default",
    ],
    billing: "token",
    inPrice: 1,
    outPrice: 5,
    cacheReadPrice: 0.1,
    tag: "",
  },
  {
    id: "claude-sonnet-4-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Kiro 正价满智商", "default"],
    billing: "token",
    inPrice: 3,
    outPrice: 15,
    cacheReadPrice: 0.3,
    tag: "",
  },
  // OpenAI GPT (8)
  {
    id: "gpt-6.3-astra",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 8,
    outPrice: 40,
    cacheReadPrice: 0.4,
    tag: "新旗舰",
  },
  {
    id: "gpt-6.2-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 2,
    outPrice: 10,
    cacheReadPrice: 0.1,
    tag: "热门",
  },
  {
    id: "gpt-6.2-astra",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 8,
    outPrice: 40,
    cacheReadPrice: 0.4,
    tag: "旗舰",
  },
  {
    id: "gpt-6.1-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 2,
    outPrice: 10,
    cacheReadPrice: 0.1,
    tag: "",
  },
  {
    id: "gpt-6-astra",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 10,
    outPrice: 50,
    cacheReadPrice: 1,
    tag: "",
  },
  {
    id: "gpt-6-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 2,
    outPrice: 10,
    cacheReadPrice: 0.2,
    tag: "",
  },
  {
    id: "gpt-5.6-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["GPT Ultra Fast", "ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 4,
    outPrice: 20,
    cacheReadPrice: 0.4,
    tag: "",
  },
  {
    id: "gpt-5.6-terra",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: ["ChatGPT【企业】pro", "ChatGPTpro", "default"],
    billing: "token",
    inPrice: 2,
    outPrice: 12,
    cacheReadPrice: 0.2,
    tag: "",
  },
  // OpenAI Image (6, per_call)
  {
    id: "gpt-image-2.6-sunburst",
    vendor: "OpenAI",
    protocol: "OpenAI Images",
    groups: ["GPT生图", "default"],
    billing: "per_call",
    inPrice: 0.0635,
    outPrice: 0,
    tag: "生图",
  },
  {
    id: "gpt-image-2.6-flare",
    vendor: "OpenAI",
    protocol: "OpenAI Images",
    groups: ["GPT生图", "default"],
    billing: "per_call",
    inPrice: 0.0635,
    outPrice: 0,
    tag: "生图",
  },
  {
    id: "gpt-image-2.5-sunburst",
    vendor: "OpenAI",
    protocol: "OpenAI Images",
    groups: ["GPT生图", "default"],
    billing: "per_call",
    inPrice: 0.0635,
    outPrice: 0,
    tag: "生图",
  },
  {
    id: "gpt-image-2.5-flare",
    vendor: "OpenAI",
    protocol: "OpenAI Images",
    groups: ["GPT生图", "default"],
    billing: "per_call",
    inPrice: 0.0635,
    outPrice: 0,
    tag: "生图",
  },
  {
    id: "gpt-image-2.5",
    vendor: "OpenAI",
    protocol: "OpenAI Images",
    groups: ["GPT生图", "default"],
    billing: "per_call",
    inPrice: 0.08025,
    outPrice: 0,
    tag: "生图",
  },
  {
    id: "gpt-image-2",
    vendor: "OpenAI",
    protocol: "OpenAI Images",
    groups: ["GPT生图", "default"],
    billing: "per_call",
    inPrice: 0.0635,
    outPrice: 0,
    tag: "生图",
  },
  // DeepSeek (3)
  {
    id: "deepseek-v4.1-flash",
    vendor: "DeepSeek",
    protocol: "OpenAI Chat",
    groups: [
      "deepseek",
      "deepseek科研",
      "deepseek官key",
      "deepseek不限量卡专属",
      "deepseek不限量科研卡专属",
      "deepseek低速高并发不限量卡专属",
      "deepseek低速高并发不限量科研卡专属",
      "default",
    ],
    billing: "token",
    inPrice: 2,
    outPrice: 8,
    cacheReadPrice: 0.04,
    tag: "高速",
  },
  {
    id: "deepseek-v4-pro",
    vendor: "DeepSeek",
    protocol: "OpenAI Chat",
    groups: ["deepseek官key", "default"],
    billing: "token",
    inPrice: 9,
    outPrice: 27,
    cacheReadPrice: 0.3,
    tag: "推理",
  },
  {
    id: "deepseek-v4.1-flash-abliterated",
    vendor: "DeepSeek",
    protocol: "OpenAI Chat",
    groups: ["无审查国模", "default"],
    billing: "token",
    inPrice: 1.32,
    outPrice: 5.4,
    cacheReadPrice: 0.72,
    tag: "无审查",
  },
  // 智谱 GLM (5)
  {
    id: "glm-5.4",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["GLM", "default"],
    billing: "token",
    inPrice: 8,
    outPrice: 28,
    cacheReadPrice: 2,
    tag: "最新",
  },
  {
    id: "glm-5.3",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["GLM", "default"],
    billing: "token",
    inPrice: 8,
    outPrice: 28,
    cacheReadPrice: 2,
    tag: "国模",
  },
  {
    id: "glm-5.3-abliterated",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["无审查国模", "default"],
    billing: "token",
    inPrice: 2,
    outPrice: 8,
    cacheReadPrice: 0.5,
    tag: "无审查",
  },
  {
    id: "glm-5.2",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["GLM", "default"],
    billing: "token",
    inPrice: 8,
    outPrice: 28,
    cacheReadPrice: 2,
    tag: "",
  },
  {
    id: "glm-5.3-flash",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["GLM", "default"],
    billing: "token",
    inPrice: 0.8,
    outPrice: 2.8,
    cacheReadPrice: 0.23,
    tag: "超值",
  },
  // Moonshot Kimi (3)
  {
    id: "kimi-k3.1-pro",
    vendor: "Moonshot Kimi",
    protocol: "OpenAI Chat",
    groups: ["高稳kimi-k3", "default"],
    billing: "token",
    inPrice: 13,
    outPrice: 68,
    cacheReadPrice: 1.3,
    tag: "新",
  },
  {
    id: "kimi-k3.1-pro-abliterated",
    vendor: "Moonshot Kimi",
    protocol: "OpenAI Chat",
    groups: ["无审查国模", "default"],
    billing: "token",
    inPrice: 3,
    outPrice: 12,
    cacheReadPrice: 0.6,
    tag: "无审查",
  },
  {
    id: "kimi-k3",
    vendor: "Moonshot Kimi",
    protocol: "OpenAI Chat",
    groups: ["高稳kimi-k3", "default"],
    billing: "token",
    inPrice: 20,
    outPrice: 100,
    cacheReadPrice: 2,
    tag: "高稳",
  },
  // 通义千问 (1)
  {
    id: "qwen4-35b-abliterated",
    vendor: "通义千问",
    protocol: "OpenAI Chat",
    groups: ["无审查国模", "default"],
    billing: "token",
    inPrice: 1,
    outPrice: 4,
    cacheReadPrice: 0.2,
    tag: "无审查",
  },
  // MiniMax (1)
  {
    id: "MiniMax-M4",
    vendor: "MiniMax",
    protocol: "OpenAI / Anthropic",
    groups: ["MiniMax科研分组", "default"],
    billing: "token",
    inPrice: 5,
    outPrice: 20,
    cacheReadPrice: 0.3,
    tag: "科研",
  },
  // 诛冬 (1)
  {
    id: "诛冬",
    vendor: "诛冬",
    protocol: "OpenAI Chat",
    groups: ["诛冬重型科研"],
    billing: "per_call",
    inPrice: 0.005,
    outPrice: 0,
    tag: "科研",
  },
] as const;

export interface EffectivePriceModelInput {
  groups: readonly string[];
  billing: string;
  inPrice: number;
  outPrice: number;
  cacheReadPrice?: number | null;
}

export type EffectiveModelPrice =
  | {
      mode: "included";
      ratio: 0;
      ratioLabel: string;
      appliedGroupName?: string;
    }
  | {
      mode: "per_call";
      unitPrice: number;
      ratio: number;
      appliedGroupName?: string;
    }
  | {
      mode: "token";
      inPrice: number;
      outPrice: number;
      cacheReadPrice: number | null;
      ratio: number;
      appliedGroupName?: string;
    }
  | {
      mode: "group";
      ratio: number;
      appliedGroupName?: string;
    };

function roundEffectivePrice(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0;
  return Math.round((value + Number.EPSILON) * 1_000_000) / 1_000_000;
}

/**
 * 按当前选定分组（或“全部”时取最低正商业倍率）计算模型真实折后价格：
 * - 指定具体分组时，使用该分组倍率（0 表示套餐内不计费）；
 * - 选择“全部”时，在模型可用分组（若存在商业分组则排除 default）中优先取最低正倍率，
 *   若仅有 0x 套餐分组则返回 included，否则按 1.0x 基础价展示。
 */
export function computeEffectiveModelPrice(
  model: EffectivePriceModelInput,
  groupFilter: string,
  groupRatioMap: ReadonlyMap<string, number>,
): EffectiveModelPrice {
  const trimmedFilter = groupFilter.trim();
  let ratio = 1.0;
  let appliedGroupName: string | undefined;

  if (trimmedFilter && trimmedFilter !== "全部") {
    const mapped = groupRatioMap.get(trimmedFilter);
    ratio =
      typeof mapped === "number" && Number.isFinite(mapped) && mapped >= 0
        ? mapped
        : 1.0;
    appliedGroupName = trimmedFilter;
  } else {
    const modelGroups = model.groups
      .map((g) => g.trim())
      .filter((g) => g.length > 0);
    const nonDefaultGroups = modelGroups.filter((g) => g !== "default");
    const candidateGroups =
      nonDefaultGroups.length > 0 ? nonDefaultGroups : modelGroups;

    let bestPositiveRatio: number | null = null;
    let bestPositiveGroup: string | undefined;
    let zeroGroup: string | undefined;

    for (const groupName of candidateGroups) {
      const mapped = groupRatioMap.get(groupName);
      if (
        typeof mapped !== "number" ||
        !Number.isFinite(mapped) ||
        mapped < 0
      ) {
        continue;
      }
      if (mapped > 0) {
        if (bestPositiveRatio === null || mapped < bestPositiveRatio) {
          bestPositiveRatio = mapped;
          bestPositiveGroup = groupName;
        }
      } else if (mapped === 0 && zeroGroup === undefined) {
        zeroGroup = groupName;
      }
    }

    if (bestPositiveRatio !== null) {
      ratio = bestPositiveRatio;
      appliedGroupName = bestPositiveGroup;
    } else if (zeroGroup !== undefined) {
      ratio = 0;
      appliedGroupName = zeroGroup;
    } else {
      ratio = 1.0;
    }
  }

  if (ratio === 0) {
    return {
      mode: "included",
      ratio: 0,
      ratioLabel: "套餐内不计费",
      ...(appliedGroupName ? { appliedGroupName } : {}),
    };
  }

  if (model.billing === "per_call") {
    return {
      mode: "per_call",
      unitPrice: roundEffectivePrice(model.inPrice * ratio),
      ratio,
      ...(appliedGroupName ? { appliedGroupName } : {}),
    };
  }

  if (model.billing === "group" && model.inPrice <= 0 && model.outPrice <= 0) {
    return {
      mode: "group",
      ratio,
      ...(appliedGroupName ? { appliedGroupName } : {}),
    };
  }

  const cacheReadPrice =
    typeof model.cacheReadPrice === "number" &&
    Number.isFinite(model.cacheReadPrice) &&
    model.cacheReadPrice > 0
      ? roundEffectivePrice(model.cacheReadPrice * ratio)
      : null;

  return {
    mode: "token",
    inPrice: roundEffectivePrice(model.inPrice * ratio),
    outPrice: roundEffectivePrice(model.outPrice * ratio),
    cacheReadPrice,
    ratio,
    ...(appliedGroupName ? { appliedGroupName } : {}),
  };
}

export function formatGroupRatioText(group: {
  ratio?: number | null;
  rateMultiplier?: number | null;
  userRateMultiplier?: number | null;
  effectiveMultiplier?: number | null;
  ratioLabel?: string | null;
  billingLabel?: string | null;
  billingType?: string | null;
  subscriptionType?: string | null;
  isSubscription?: boolean | null;
}): string {
  if (isSubscriptionGroup(group)) {
    return (
      group.billingLabel?.trim() || group.ratioLabel?.trim() || "套餐不限量"
    );
  }
  const billingType = group.billingType?.trim().toLowerCase() || "";
  if (billingType === "per_call") {
    return group.billingLabel?.trim() || group.ratioLabel?.trim() || "按次计费";
  }
  const explicitLabel =
    group.ratioLabel?.trim() || group.billingLabel?.trim() || "";
  const eff =
    group.userRateMultiplier ??
    group.effectiveMultiplier ??
    group.ratio ??
    group.rateMultiplier;
  if (
    typeof group.userRateMultiplier === "number" &&
    Number.isFinite(group.userRateMultiplier) &&
    group.userRateMultiplier > 0
  ) {
    return `${group.userRateMultiplier.toFixed(2)}x`;
  }
  if (explicitLabel) {
    return explicitLabel;
  }
  if (typeof eff === "number" && Number.isFinite(eff)) {
    if (eff === 0) return "套餐计费";
    if (eff > 0) return `${eff.toFixed(2)}x`;
  }
  return "标准倍率";
}

export function getGroupRatioBadge(
  groupName: string | null | undefined,
): string {
  if (!groupName) return "默认分组";
  const found = ZHUDONG_FALLBACK_GROUPS.find((g) => g.name === groupName);
  return found?.ratioText ?? "标准倍率";
}

function isOpenAiResponsesModel(model: string): boolean {
  const lower = model.trim().toLowerCase();
  if (!lower || !isChatCapableModel(lower)) return false;
  return (
    lower.startsWith("gpt") ||
    lower.startsWith("o1") ||
    lower.startsWith("o3") ||
    lower.startsWith("o4") ||
    lower.startsWith("codex")
  );
}

/**
 * 为 Codex 生成 `modelCatalog` 附加模型清单（主选模型居首，按同协议保留同分组可用对话模型），
 * 确保写入 `~/.codex/cc-switch-model-catalog.json` 后，主选模型（如 `gpt-6.3-astra`）及同分组其他模型
 * 均可直接在 Codex 模型选择器中切换，并自动剔除工具/生图等非对话模型。
 */
export function deriveCodexCatalogExtraModels(
  primaryModel: string,
  modelOptions: readonly string[],
): string[] {
  const trimmedPrimary = primaryModel.trim();
  const result: string[] = [];
  const seen = new Set<string>();
  const pushUnique = (id: string) => {
    const trimmed = id.trim();
    if (!trimmed || seen.has(trimmed)) return;
    seen.add(trimmed);
    result.push(trimmed);
  };

  if (trimmedPrimary && isChatCapableModel(trimmedPrimary)) {
    pushUnique(trimmedPrimary);
  }

  const lowerPrimary = trimmedPrimary.toLowerCase();
  const primaryIsClaude = lowerPrimary.startsWith("claude");
  const primaryIsResponses = isOpenAiResponsesModel(trimmedPrimary);

  for (const raw of modelOptions) {
    const candidate = raw.trim();
    if (!candidate || seen.has(candidate)) continue;
    if (!isChatCapableModel(candidate)) continue;
    const lowerCandidate = candidate.toLowerCase();
    if (primaryIsClaude) {
      if (!lowerCandidate.startsWith("claude")) continue;
    } else if (primaryIsResponses) {
      if (!isOpenAiResponsesModel(candidate)) continue;
    } else if (
      lowerPrimary &&
      (lowerCandidate.startsWith("claude") || isOpenAiResponsesModel(candidate))
    ) {
      continue;
    }
    pushUnique(candidate);
  }

  return result;
}
