import type { AppId } from "@/lib/api/types";
import type { ZhudongDesktopInstallerAppId } from "@/lib/api/zhudong";
import type { ToolName } from "@/components/apps/useToolManagement";

export const ZHUDONG_SITE_HOST = "zdai.xyz";
export const ZHUDONG_SITE_ORIGIN = "https://zdai.xyz";
export const ZHUDONG_OPENAI_BASE = `${ZHUDONG_SITE_ORIGIN}/v1`;
export const ZHUDONG_DOCS_URL = `${ZHUDONG_SITE_ORIGIN}/docs`;
export const ZHUDONG_CONSOLE_URL = `${ZHUDONG_SITE_ORIGIN}/console`;
export const ZHUDONG_TOPUP_URL = `${ZHUDONG_SITE_ORIGIN}/console/topup`;
export const ZHUDONG_TOKEN_URL = `${ZHUDONG_SITE_ORIGIN}/console/token`;
export const ZHUDONG_TUTORIAL_VIDEO_URL = `${ZHUDONG_SITE_ORIGIN}/client/tutorial.mp4`;
export const ZHUDONG_TUTORIAL_PAGE_URL = `${ZHUDONG_SITE_ORIGIN}/client/#tutorial`;
export const ZHUDONG_QQ_GROUP = "534440158";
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
      "GLM",
      "MiniMax官key无限制",
      "Claude Code官方纯血max-可外接",
      "诛冬重型科研",
    ],
    defaultModel: "gpt-6.2-sol",
    suggestedModels: [
      "gpt-6.2-sol",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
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
      "诛冬重型科研",
      "deepseek不限量科研卡专属",
      "deepseek不限量卡专属",
      "deepseek低速高并发不限量科研卡专属",
      "deepseek低速高并发不限量卡专属",
    ],
    defaultModel: "deepseek-v4.1-flash",
    suggestedModels: ["deepseek-v4.1-flash", "deepseek-v4-pro", "诛冬"],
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
      "诛冬重型科研",
      "deepseek不限量科研卡专属",
      "deepseek不限量卡专属",
      "deepseek低速高并发不限量科研卡专属",
      "deepseek低速高并发不限量卡专属",
    ],
    defaultModel: "deepseek-v4.1-flash",
    suggestedModels: ["deepseek-v4.1-flash", "deepseek-v4-pro", "诛冬"],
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
      "MiniMax官key无限制",
    ],
    defaultModel: "claude-sonnet-5-5",
    suggestedModels: [
      "claude-sonnet-5-5",
      "claude-opus-5-5",
      "gpt-6.2-astra",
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
      "包含 /v1，自动配置 wire_api = responses 与 disable_response_storage",
    recommendedGroups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
    ],
    defaultModel: "gpt-6.2-astra",
    suggestedModels: [
      "gpt-6.2-astra",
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
      "MiniMax官key无限制",
    ],
    defaultModel: "gpt-6.2-sol",
    suggestedModels: [
      "gpt-6.2-sol",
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
    suggestedModels: ["gemini-2.5-pro", "gemini-2.5-flash"],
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
    suggestedModels: ["kimi-k3.1-pro", "kimi-k3"],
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

interface GroupModelCandidate {
  id: string;
  groups: readonly string[];
}

interface TokenModelLimitsLike {
  modelLimitsEnabled?: boolean;
  modelLimits?: string | null;
}

function parseTokenModelLimits(
  token?: TokenModelLimitsLike | null,
): string[] | null {
  if (!token?.modelLimitsEnabled) return null;
  const raw = token.modelLimits?.trim();
  if (!raw) return null;
  const parsed: string[] = [];
  const seen = new Set<string>();
  for (const part of raw.split(/[,，\s]+/)) {
    const id = part.trim();
    if (id && !seen.has(id)) {
      seen.add(id);
      parsed.push(id);
    }
  }
  return parsed.length > 0 ? parsed : null;
}

function prioritizeAppModelsWithin(
  candidates: readonly string[],
  app: Pick<ZhudongAppSpec, "defaultModel" | "suggestedModels">,
): string[] {
  const candidateSet = new Set(candidates);
  const ordered: string[] = [];
  const seen = new Set<string>();
  const push = (id: string) => {
    if (id && candidateSet.has(id) && !seen.has(id)) {
      seen.add(id);
      ordered.push(id);
    }
  };
  push(app.defaultModel);
  for (const id of app.suggestedModels) {
    push(id);
  }
  for (const id of candidates) {
    push(id);
  }
  return ordered;
}

export interface GroupModelResolution {
  /** 严格可用的模型列表（所属分组可用模型 ∩ 令牌白名单），绝不泄露跨分组模型 */
  options: string[];
  /** 所属分组本身支持的全部模型（未套用令牌白名单前） */
  groupModels: string[];
  /** 令牌启用的模型白名单（未启用或为空时为 null） */
  tokenLimits: string[] | null;
  /** 令牌白名单与所属分组可用模型零交集（分组有可用模型，但令牌白名单全部落在该分组之外） */
  hasModelLimitsConflict: boolean;
  /** 令牌白名单中不属于当前分组的无效模型（含完全冲突或部分越界） */
  invalidTokenLimits: string[];
}

/**
 * 严格按令牌所在分组（及令牌自身模型白名单）解析可选模型列表与冲突诊断：
 * - 分组有匹配模型时，绝不混入其他分组或应用通用推荐模型；
 * - 令牌启用 `modelLimitsEnabled` 时，严格取「分组可用模型 ∩ 令牌白名单」，交集为空时返回空数组并标记 `hasModelLimitsConflict = true`（绝不把跨分组的无效白名单展示为可选项）；
 * - 实时目录确认某专属分组当前无任何可用模型时，同样返回空数组，不泄露无效白名单；
 * - 仅在未指定分组，或离线兜底目录未收录该自定义新分组时，才回退使用令牌白名单或应用通用推荐模型。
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

  const collectGroupModels = (
    sources: readonly (readonly GroupModelCandidate[] | null | undefined)[],
  ): string[] => {
    if (!trimmedGroup) return [];
    const matched: string[] = [];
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
          matched.push(m.id);
        }
      }
    }
    return matched;
  };

  const resolveWithinGroup = (
    rawGroupModels: string[],
  ): GroupModelResolution => {
    const groupModels = prioritizeAppModelsWithin(rawGroupModels, app);
    if (!tokenLimits) {
      return {
        options: groupModels,
        groupModels,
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
      tokenLimits,
      hasModelLimitsConflict: intersected.length === 0,
      invalidTokenLimits,
    };
  };

  if (hasLivePricing && liveModels) {
    const groupMatched = collectGroupModels([liveModels]);
    if (groupMatched.length > 0) {
      return resolveWithinGroup(groupMatched);
    }

    if (trimmedGroup !== "") {
      return {
        options: [],
        groupModels: [],
        tokenLimits,
        hasModelLimitsConflict: false,
        invalidTokenLimits: tokenLimits ? [...tokenLimits] : [],
      };
    }

    if (tokenLimits) {
      return {
        options: prioritizeAppModelsWithin(tokenLimits, app),
        groupModels: [],
        tokenLimits,
        hasModelLimitsConflict: false,
        invalidTokenLimits: [],
      };
    }

    const liveIds = new Set(liveModels.map((m) => m.id).filter(Boolean));

    const fallback: string[] = [];
    const seen = new Set<string>();
    const pushUnique = (id: string) => {
      if (id && !seen.has(id)) {
        seen.add(id);
        fallback.push(id);
      }
    };
    for (const id of app.suggestedModels) {
      if (liveIds.has(id)) pushUnique(id);
    }
    if (fallback.length === 0) {
      for (const m of liveModels.slice(0, 20)) {
        pushUnique(m.id);
      }
    }
    if (fallback.length === 0) {
      for (const id of app.suggestedModels) {
        pushUnique(id);
      }
    }
    return {
      options: prioritizeAppModelsWithin(fallback, app),
      groupModels: [],
      tokenLimits: null,
      hasModelLimitsConflict: false,
      invalidTokenLimits: [],
    };
  }

  const offlineMatched = collectGroupModels([liveModels, fallbackModels]);
  if (offlineMatched.length > 0) {
    return resolveWithinGroup(offlineMatched);
  }

  if (tokenLimits) {
    return {
      options: prioritizeAppModelsWithin(tokenLimits, app),
      groupModels: [],
      tokenLimits,
      hasModelLimitsConflict: false,
      invalidTokenLimits: [],
    };
  }

  return {
    options: prioritizeAppModelsWithin(
      [app.defaultModel, ...app.suggestedModels],
      app,
    ),
    groupModels: [],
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

export interface FallbackGroupCatalogItem {
  name: string;
  ratioText: string;
  numericRatio?: number;
  note: string;
  highlight: boolean;
  category: "Claude" | "OpenAI" | "DeepSeek" | "国产模型" | "绘画" | "科研";
}

export const ZHUDONG_FALLBACK_GROUPS: readonly FallbackGroupCatalogItem[] = [
  {
    name: "Claude Code官方纯血max-可外接",
    ratioText: "1.38x",
    numericRatio: 1.38,
    note: "官方满血号池，支持直接外接 Claude Code 及主流 AI 桌面客户端",
    highlight: true,
    category: "Claude",
  },
  {
    name: "Claude Kiro 正价满智商",
    ratioText: "0.32x",
    numericRatio: 0.32,
    note: "Kiro 官号号池，稳定高缓存，长文叙事与日常开发高性价比",
    highlight: false,
    category: "Claude",
  },
  {
    name: "Claude Kiro 科研",
    ratioText: "0.66x",
    numericRatio: 0.66,
    note: "Kiro 官号号池，智商在线 科研",
    highlight: false,
    category: "Claude",
  },
  {
    name: "ChatGPT【企业】propmax",
    ratioText: "0.22x",
    numericRatio: 0.22,
    note: "ChatGPT 企业级满配线路，Codex 与桌面客户端主力首选",
    highlight: true,
    category: "OpenAI",
  },
  {
    name: "ChatGPT【企业】pro",
    ratioText: "0.20x",
    numericRatio: 0.2,
    note: "ChatGPT 企业线路，全模型稳定高并发输出",
    highlight: false,
    category: "OpenAI",
  },
  {
    name: "ChatGPTpro",
    ratioText: "0.16x",
    numericRatio: 0.16,
    note: "高性价比 ChatGPT Pro 线路",
    highlight: false,
    category: "OpenAI",
  },
  {
    name: "GPT生图",
    ratioText: "按次计费",
    note: "单张约 ¥0.05–0.07，支持 gpt-image-2 / 2.5 / 2.6 系列",
    highlight: false,
    category: "绘画",
  },
  {
    name: "deepseek",
    ratioText: "0.12x",
    numericRatio: 0.12,
    note: "支持 DeepSeek 模型，等同于官 Key，日常 95+ 缓存",
    highlight: true,
    category: "DeepSeek",
  },
  {
    name: "deepseek科研",
    ratioText: "0.18x",
    numericRatio: 0.18,
    note: "激活词：猪猪侠，自带科研功能",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek官key",
    ratioText: "0.35x 低谷 / 0.7x 高峰",
    numericRatio: 0.35,
    note: "官方原生 Key，低谷 0.35 倍率 / 高峰 0.7 倍率自动切换",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek不限量科研卡专属",
    ratioText: "套餐计费",
    note: "配合 DeepSeek 不限量订阅卡专属通道",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek不限量卡专属",
    ratioText: "套餐计费",
    note: "配合 DeepSeek 不限量订阅卡专属通道",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek低速高并发不限量科研卡专属",
    ratioText: "套餐计费",
    note: "低速高并发不限量科研订阅卡专属通道",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "deepseek低速高并发不限量卡专属",
    ratioText: "套餐计费",
    note: "低速高并发不限量订阅卡专属通道",
    highlight: false,
    category: "DeepSeek",
  },
  {
    name: "MiniMax官key无限制",
    ratioText: "0.60x",
    numericRatio: 0.6,
    note: "官方直连无限制 MiniMax-M4，自带科研",
    highlight: true,
    category: "国产模型",
  },
  {
    name: "高稳kimi-k3",
    ratioText: "0.12x",
    numericRatio: 0.12,
    note: "支持 kimi-k3 / kimi-k3.1-pro，超长上下文正常缓存",
    highlight: false,
    category: "国产模型",
  },
  {
    name: "GLM",
    ratioText: "0.12x",
    numericRatio: 0.12,
    note: "支持 glm-5.3 / glm-5.2 / glm-5.3-flash 全系智谱模型",
    highlight: false,
    category: "国产模型",
  },
  {
    name: "诛冬重型科研",
    ratioText: "按次 ¥0.005",
    numericRatio: 1,
    note: "单次调用 0.005，激活词诛冬，专属科研模型",
    highlight: true,
    category: "科研",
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
    | "诛冬";
  protocol: string;
  groups: readonly string[];
  billing: "token" | "per_call" | "group";
  inPrice: number;
  outPrice: number;
  tag: string;
}

export const ZHUDONG_FALLBACK_MODELS: readonly FallbackModelCatalogItem[] = [
  // Anthropic Claude (15)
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
    inPrice: 1.28,
    outPrice: 6.4,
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
    inPrice: 0.64,
    outPrice: 3.2,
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
    inPrice: 0.64,
    outPrice: 3.2,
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
    inPrice: 1.6,
    outPrice: 8,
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
    inPrice: 1.6,
    outPrice: 8,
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
    inPrice: 1.6,
    outPrice: 8,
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
    inPrice: 1.6,
    outPrice: 8,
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
    inPrice: 1.6,
    outPrice: 8,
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
    inPrice: 0.96,
    outPrice: 4.8,
    tag: "推荐",
  },
  {
    id: "claude-sonnet-4-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Kiro 正价满智商", "default"],
    billing: "token",
    inPrice: 0.96,
    outPrice: 4.8,
    tag: "",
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
    inPrice: 0.032,
    outPrice: 0.16,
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
    inPrice: 0.32,
    outPrice: 1.6,
    tag: "",
  },
  {
    id: "claude-fable-5-2",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Code官方纯血max-可外接"],
    billing: "token",
    inPrice: 11.04,
    outPrice: 55.2,
    tag: "长文",
  },
  {
    id: "claude-fable-5-1",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Code官方纯血max-可外接", "Claude Kiro 科研", "default"],
    billing: "token",
    inPrice: 13.8,
    outPrice: 69,
    tag: "",
  },
  {
    id: "claude-fable-5",
    vendor: "Anthropic",
    protocol: "Anthropic / OpenAI",
    groups: ["Claude Code官方纯血max-可外接"],
    billing: "token",
    inPrice: 13.8,
    outPrice: 69,
    tag: "",
  },
  // OpenAI GPT & Image (13)
  {
    id: "gpt-6.2-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
      "default",
    ],
    billing: "token",
    inPrice: 0.12,
    outPrice: 0.6,
    tag: "热门",
  },
  {
    id: "gpt-6.2-astra",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
      "default",
    ],
    billing: "token",
    inPrice: 0.48,
    outPrice: 2.4,
    tag: "旗舰",
  },
  {
    id: "gpt-6-astra",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
      "default",
    ],
    billing: "token",
    inPrice: 0.6,
    outPrice: 3,
    tag: "",
  },
  {
    id: "gpt-6.1-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
      "default",
    ],
    billing: "token",
    inPrice: 0.12,
    outPrice: 0.6,
    tag: "",
  },
  {
    id: "gpt-6-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
      "default",
    ],
    billing: "token",
    inPrice: 0.12,
    outPrice: 0.6,
    tag: "",
  },
  {
    id: "gpt-5.6-sol",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
      "default",
    ],
    billing: "token",
    inPrice: 0.24,
    outPrice: 1.2,
    tag: "",
  },
  {
    id: "gpt-5.6-terra",
    vendor: "OpenAI",
    protocol: "OpenAI Chat / Responses",
    groups: [
      "ChatGPT【企业】propmax",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
      "default",
    ],
    billing: "token",
    inPrice: 0.12,
    outPrice: 0.72,
    tag: "",
  },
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
    inPrice: 0.0803,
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
  // DeepSeek (2)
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
    billing: "group",
    inPrice: 0,
    outPrice: 0,
    tag: "高速",
  },
  {
    id: "deepseek-v4-pro",
    vendor: "DeepSeek",
    protocol: "OpenAI Chat",
    groups: [
      "deepseek",
      "deepseek科研",
      "deepseek官key",
      "deepseek不限量卡专属",
      "deepseek不限量科研卡专属",
      "default",
    ],
    billing: "token",
    inPrice: 1.08,
    outPrice: 3.24,
    tag: "推理",
  },
  // Zhipu GLM (3)
  {
    id: "glm-5.3",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["GLM", "default"],
    billing: "token",
    inPrice: 0.96,
    outPrice: 3.36,
    tag: "国模",
  },
  {
    id: "glm-5.2",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["GLM", "default"],
    billing: "token",
    inPrice: 0.96,
    outPrice: 3.36,
    tag: "",
  },
  {
    id: "glm-5.3-flash",
    vendor: "智谱 GLM",
    protocol: "OpenAI Chat",
    groups: ["GLM", "default"],
    billing: "token",
    inPrice: 0.096,
    outPrice: 0.336,
    tag: "超值",
  },
  // Moonshot Kimi (2)
  {
    id: "kimi-k3",
    vendor: "Moonshot Kimi",
    protocol: "OpenAI Chat",
    groups: ["高稳kimi-k3", "default"],
    billing: "token",
    inPrice: 1.6,
    outPrice: 8,
    tag: "高稳",
  },
  {
    id: "kimi-k3.1-pro",
    vendor: "Moonshot Kimi",
    protocol: "OpenAI Chat",
    groups: ["高稳kimi-k3", "default"],
    billing: "token",
    inPrice: 1.04,
    outPrice: 5.44,
    tag: "新",
  },
  // MiniMax (2)
  {
    id: "MiniMax-M4",
    vendor: "MiniMax",
    protocol: "OpenAI / Anthropic",
    groups: ["MiniMax官key无限制", "default"],
    billing: "token",
    inPrice: 0.6,
    outPrice: 2.4,
    tag: "科研",
  },
  {
    id: "sn-minimax-m4",
    vendor: "MiniMax",
    protocol: "OpenAI / Anthropic",
    groups: ["MiniMax官key无限制", "default"],
    billing: "token",
    inPrice: 0.6,
    outPrice: 2.4,
    tag: "",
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

export function getGroupRatioBadge(
  groupName: string | null | undefined,
): string {
  if (!groupName) return "默认分组";
  const found = ZHUDONG_FALLBACK_GROUPS.find((g) => g.name === groupName);
  return found?.ratioText ?? "标准倍率";
}
