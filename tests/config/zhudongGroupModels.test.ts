import { describe, expect, it } from "vitest";
import {
  buildZhudongSiteUrl,
  classifyZhudongModel,
  computeEffectiveModelPrice,
  deriveCodexCatalogExtraModels,
  formatGroupRatioText,
  getModelCategoryMeta,
  inspectGroupModelOptions,
  isChatCapableModel,
  isSafeQrImageSource,
  isSafeZhudongPaymentUrl,
  resolveAppRecommendedGroups,
  resolveGroupModelOptions,
  resolveZhudongExternalUrl,
  ZHUDONG_APP_MAP,
  ZHUDONG_APPS,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_FALLBACK_MODELS,
  ZHUDONG_QQ_GROUP,
  ZHUDONG_SITE_URLS,
} from "@/config/zhudongCatalog";

const workbuddy = ZHUDONG_APP_MAP.workbuddy!;
const codex = ZHUDONG_APP_MAP.codex!;
const claude = ZHUDONG_APP_MAP.claude!;
const dsh = ZHUDONG_APP_MAP.dsh!;
const dshDesktop = ZHUDONG_APP_MAP["dsh-desktop"]!;

const liveModels = [
  { id: "诛冬", groups: ["诛冬重型科研"] },
  { id: "gpt-6.2-sol", groups: ["ChatGPTpro", "ChatGPT【企业】pro"] },
  { id: "gpt-6.2-astra", groups: ["ChatGPTpro", "ChatGPT【企业】pro"] },
  {
    id: "deepseek-v4-pro",
    groups: ["deepseek", "deepseek科研", "deepseek官key"],
  },
  {
    id: "deepseek-v4.1-flash",
    groups: [
      "deepseek",
      "deepseek科研",
      "deepseek官key",
      "deepseek不限量科研卡专属",
    ],
  },
  { id: "glm-5.4", groups: ["GLM"] },
  { id: "glm-5.3", groups: ["GLM"] },
  { id: "claude-sonnet-5-5", groups: ["Claude Code官方纯血max-可外接"] },
] as const;

describe("resolveGroupModelOptions & inspectGroupModelOptions", () => {
  it("never mixes other groups' models into a single-model group like 诛冬重型科研", () => {
    for (const app of [workbuddy, dsh, dshDesktop]) {
      expect(
        resolveGroupModelOptions({
          app,
          group: "诛冬重型科研",
          hasLivePricing: true,
          liveModels,
        }),
      ).toEqual(["诛冬"]);

      expect(
        resolveGroupModelOptions({
          app,
          group: "诛冬重型科研",
          hasLivePricing: false,
          liveModels: null,
        }),
      ).toEqual(["诛冬"]);
    }
  });

  it("blocks conflicting out-of-group token modelLimits (both string and array) instead of leaking cross-group models", () => {
    const liveConflict = inspectGroupModelOptions({
      app: dsh,
      group: "诛冬重型科研",
      token: {
        modelLimitsEnabled: true,
        modelLimits: "deepseek-v4.1-flash,deepseek-v4-pro",
      },
      hasLivePricing: true,
      liveModels,
    });
    expect(liveConflict.options).toEqual([]);
    expect(liveConflict.groupModels).toEqual(["诛冬"]);
    expect(liveConflict.hasModelLimitsConflict).toBe(true);
    expect(liveConflict.invalidTokenLimits).toEqual([
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
    ]);

    // Sub2API native modelLimitsList array support
    const arrayConflict = inspectGroupModelOptions({
      app: dsh,
      group: "诛冬重型科研",
      token: {
        modelLimitsEnabled: true,
        modelLimitsList: ["deepseek-v4.1-flash", "deepseek-v4-pro"],
      },
      hasLivePricing: true,
      liveModels,
    });
    expect(arrayConflict.options).toEqual([]);
    expect(arrayConflict.hasModelLimitsConflict).toBe(true);

    const offlineConflict = inspectGroupModelOptions({
      app: dsh,
      group: "诛冬重型科研",
      token: {
        modelLimitsEnabled: true,
        modelLimits: "deepseek-v4.1-flash,deepseek-v4-pro",
      },
      hasLivePricing: false,
      liveModels: null,
    });
    expect(offlineConflict.options).toEqual([]);
    expect(offlineConflict.groupModels).toEqual(["诛冬"]);
    expect(offlineConflict.hasModelLimitsConflict).toBe(true);

    // Partial overlap keeps only valid in-group models and strips cross-group entries
    const partial = inspectGroupModelOptions({
      app: dsh,
      group: "诛冬重型科研",
      token: {
        modelLimitsEnabled: true,
        modelLimits: "deepseek-v4.1-flash,诛冬",
      },
      hasLivePricing: true,
      liveModels,
    });
    expect(partial.options).toEqual(["诛冬"]);
    expect(partial.hasModelLimitsConflict).toBe(false);
    expect(partial.invalidTokenLimits).toEqual(["deepseek-v4.1-flash"]);
  });

  it("matches live Sub2API DeepSeek, MiniMax, GLM, and unreviewed group catalogs in both online and offline modes", () => {
    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek",
        hasLivePricing: true,
        liveModels,
      }),
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek科研",
        hasLivePricing: true,
        liveModels,
      }),
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek官key",
        hasLivePricing: true,
        liveModels,
      }),
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);

    // Verify offline fallback catalog matches live Sub2API status-meta
    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["deepseek-v4.1-flash"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek科研",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["deepseek-v4.1-flash"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek官key",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "无审查国模",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual([
      "deepseek-v4.1-flash-abliterated",
      "glm-5.3-abliterated",
      "kimi-k3.1-pro-abliterated",
      "qwen4-35b-abliterated",
    ]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek低速高并发不限量卡专属",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["deepseek-v4.1-flash"]);

    expect(
      resolveGroupModelOptions({
        app: workbuddy,
        group: "MiniMax科研分组",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["MiniMax-M4"]);

    const glmModels = resolveGroupModelOptions({
      app: workbuddy,
      group: "GLM",
      hasLivePricing: false,
      liveModels: null,
    });
    expect(glmModels).toContain("glm-5.4");
    expect(glmModels).toContain("glm-5.3");
    expect(glmModels).toContain("glm-5.2");
    expect(glmModels).toContain("glm-5.3-flash");

    const gptUltraFastModels = resolveGroupModelOptions({
      app: codex,
      group: "GPT Ultra Fast",
      hasLivePricing: false,
      liveModels: null,
    });
    expect(gptUltraFastModels).toContain("gpt-6.3-astra");
    expect(gptUltraFastModels).toContain("gpt-6.2-sol");
    expect(gptUltraFastModels).not.toContain("gpt-5.6-terra");

    const chatgptProModels = resolveGroupModelOptions({
      app: codex,
      group: "ChatGPTpro",
      hasLivePricing: false,
      liveModels: null,
    });
    expect(chatgptProModels).toContain("gpt-5.6-terra");

    expect(ZHUDONG_QQ_GROUP).toBe("685293105");
    expect(codex.recommendedGroups).toEqual([
      "GPT Ultra Fast",
      "ChatGPT【企业】pro",
      "ChatGPTpro",
    ]);
    expect(dsh.recommendedGroups[0]).toBe("deepseek");
    expect(dsh.recommendedGroups).toContain("无审查国模");
    expect(dshDesktop.recommendedGroups).toContain("无审查国模");
    expect(workbuddy.recommendedGroups).toContain("无审查国模");
    expect(workbuddy.recommendedGroups).toContain("MiniMax科研分组");

    expect(ZHUDONG_FALLBACK_GROUPS).toHaveLength(19);
    expect(ZHUDONG_FALLBACK_MODELS).toHaveLength(43);
    expect(
      ZHUDONG_FALLBACK_GROUPS.some((g) => g.name === "GPT Ultra Fast"),
    ).toBe(true);
    expect(ZHUDONG_FALLBACK_GROUPS.some((g) => g.name === "无审查国模")).toBe(
      true,
    );
    expect(
      ZHUDONG_FALLBACK_GROUPS.some((g) => g.name === "MiniMax科研分组"),
    ).toBe(true);
  });

  it("keeps strict per-group isolation and prioritizes app default/suggested only when in-group", () => {
    const wbResult = resolveGroupModelOptions({
      app: workbuddy,
      group: "ChatGPTpro",
      hasLivePricing: true,
      liveModels,
    });
    expect(wbResult).toEqual(["gpt-6.2-sol", "gpt-6.2-astra"]);

    const codexResult = resolveGroupModelOptions({
      app: codex,
      group: "ChatGPTpro",
      hasLivePricing: true,
      liveModels,
    });
    expect(codexResult).toEqual(["gpt-6.2-astra", "gpt-6.2-sol"]);
  });

  it("enforces token modelLimitsEnabled allowlist within the group", () => {
    const restricted = resolveGroupModelOptions({
      app: workbuddy,
      group: "ChatGPTpro",
      token: {
        modelLimitsEnabled: true,
        modelLimits: "gpt-6.2-astra",
      },
      hasLivePricing: true,
      liveModels,
    });
    expect(restricted).toEqual(["gpt-6.2-astra"]);
  });

  it("also keeps strict group isolation when falling back offline", () => {
    const offline = resolveGroupModelOptions({
      app: workbuddy,
      group: "GLM",
      hasLivePricing: false,
      liveModels: null,
      fallbackModels: liveModels,
    });
    expect(offline).toEqual(["glm-5.4", "glm-5.3"]);
  });

  it("matches whitespace-padded group names in both m.groups and group input", () => {
    const paddedLiveModels = [
      { id: "诛冬", groups: [" 诛冬重型科研 "] },
      { id: "gpt-6.2-sol", groups: ["ChatGPTpro"] },
    ] as const;

    expect(
      resolveGroupModelOptions({
        app: workbuddy,
        group: "  诛冬重型科研  ",
        hasLivePricing: true,
        liveModels: paddedLiveModels,
      }),
    ).toEqual(["诛冬"]);
  });

  it("returns empty list instead of cross-group or token-limit models when a dedicated live group has 0 models", () => {
    expect(
      resolveGroupModelOptions({
        app: workbuddy,
        group: "已下架专属分组",
        hasLivePricing: true,
        liveModels,
      }),
    ).toEqual([]);

    const withLimits = inspectGroupModelOptions({
      app: workbuddy,
      group: "空专属分组",
      token: {
        modelLimitsEnabled: true,
        modelLimits: "custom-model-a, custom-model-b",
      },
      hasLivePricing: true,
      liveModels,
    });
    expect(withLimits.options).toEqual([]);
    expect(withLimits.hasModelLimitsConflict).toBe(false);
    expect(withLimits.invalidTokenLimits).toEqual([
      "custom-model-a",
      "custom-model-b",
    ]);
  });

  it("honors token modelLimits directly when group is empty (e.g. Single-Key mode for an unlisted future group)", () => {
    const result = inspectGroupModelOptions({
      app: workbuddy,
      group: "",
      token: {
        modelLimitsEnabled: true,
        modelLimits: "future-model-x, future-model-y",
      },
      hasLivePricing: true,
      liveModels,
    });
    expect(result.options).toEqual(["future-model-x", "future-model-y"]);
    expect(result.hasModelLimitsConflict).toBe(false);
  });

  it("never leaks cross-group live models into default group when no live model belongs to default", () => {
    const defaultResult = resolveGroupModelOptions({
      app: workbuddy,
      group: "default",
      hasLivePricing: true,
      liveModels,
    });
    expect(defaultResult).toEqual([]);

    const withExplicitDefault = resolveGroupModelOptions({
      app: workbuddy,
      group: "default",
      hasLivePricing: true,
      liveModels: [
        ...liveModels,
        { id: "default-tier-model", groups: ["default"] },
      ],
    });
    expect(withExplicitDefault).toEqual(["default-tier-model"]);

    const emptyGroupResult = resolveGroupModelOptions({
      app: { defaultModel: "unlisted-default", suggestedModels: [] },
      group: "",
      hasLivePricing: true,
      liveModels,
    });
    expect(emptyGroupResult).toHaveLength(liveModels.length);
    expect(new Set(emptyGroupResult)).toEqual(
      new Set(liveModels.map((m) => m.id)),
    );
    // Within each model family, newer versions and flagship tiers sort first
    expect(emptyGroupResult.indexOf("gpt-6.2-astra")).toBeLessThan(
      emptyGroupResult.indexOf("gpt-6.2-sol"),
    );
    expect(emptyGroupResult.indexOf("deepseek-v4.1-flash")).toBeLessThan(
      emptyGroupResult.indexOf("deepseek-v4-pro"),
    );
    expect(emptyGroupResult.indexOf("glm-5.4")).toBeLessThan(
      emptyGroupResult.indexOf("glm-5.3"),
    );
  });

  it("excludes deepseek-tools-* and other non-chat utility/media models from coding client dropdowns", () => {
    const deepseekOfficialWithTools = [
      { id: "deepseek-tools-asr", groups: ["deepseek官key"] },
      { id: "deepseek-tools-fetch", groups: ["deepseek官key"] },
      { id: "deepseek-tools-ocr", groups: ["deepseek官key"] },
      { id: "deepseek-tools-search", groups: ["deepseek官key"] },
      { id: "deepseek-tools-tts", groups: ["deepseek官key"] },
      { id: "deepseek-v4-pro", groups: ["deepseek官key"] },
      { id: "deepseek-v4.1-flash", groups: ["deepseek官key"] },
    ] as const;

    for (const app of ZHUDONG_APPS) {
      const res = inspectGroupModelOptions({
        app,
        group: "deepseek官key",
        hasLivePricing: true,
        liveModels: deepseekOfficialWithTools,
      });
      expect(res.isNonChatOnlyGroup).toBe(false);
      expect(res.options).not.toContain("deepseek-tools-asr");
      expect(res.options).not.toContain("deepseek-tools-fetch");
      expect(res.options).not.toContain("deepseek-tools-ocr");
      expect(res.options).not.toContain("deepseek-tools-search");
      expect(res.options).not.toContain("deepseek-tools-tts");
      expect(res.filteredNonChatModels).toHaveLength(5);
      expect(new Set(res.options)).toEqual(
        new Set(["deepseek-v4.1-flash", "deepseek-v4-pro"]),
      );
      expect(res.options[0]).toBe("deepseek-v4.1-flash");
    }
  });

  it("detects pure non-chat groups like GPT生图 and dynamic non-text outputModalities", () => {
    const imageOnlyLive = [
      {
        id: "gpt-image-2.6-sunburst",
        groups: ["GPT生图"],
        outputModalities: ["image"],
      },
      {
        id: "gpt-image-2.5",
        groups: ["GPT生图"],
        outputModalities: ["image"],
      },
      {
        id: "brand-new-canvas-v9",
        groups: ["自定义画图组"],
        outputModalities: ["image"],
      },
      {
        id: "brand-new-voice-v3",
        groups: ["自定义语音组"],
        outputModalities: ["audio"],
      },
    ] as const;

    const gptImageRes = inspectGroupModelOptions({
      app: codex,
      group: "GPT生图",
      hasLivePricing: true,
      liveModels: imageOnlyLive,
    });
    expect(gptImageRes.options).toEqual([]);
    expect(gptImageRes.groupModels).toEqual([]);
    expect(gptImageRes.isNonChatOnlyGroup).toBe(true);
    expect(gptImageRes.filteredNonChatModels).toEqual([
      "gpt-image-2.6-sunburst",
      "gpt-image-2.5",
    ]);

    // Offline fallback also protects coding clients from GPT生图
    const offlineImageRes = inspectGroupModelOptions({
      app: workbuddy,
      group: "GPT生图",
      hasLivePricing: false,
      liveModels: null,
    });
    expect(offlineImageRes.options).toEqual([]);
    expect(offlineImageRes.isNonChatOnlyGroup).toBe(true);
    expect(offlineImageRes.filteredNonChatModels.length).toBeGreaterThan(0);

    // Dynamic unknown model name excluded strictly by outputModalities
    const dynamicCanvasRes = inspectGroupModelOptions({
      app: workbuddy,
      group: "自定义画图组",
      hasLivePricing: true,
      liveModels: imageOnlyLive,
    });
    expect(dynamicCanvasRes.options).toEqual([]);
    expect(dynamicCanvasRes.isNonChatOnlyGroup).toBe(true);
    expect(
      classifyZhudongModel("brand-new-canvas-v9", {
        outputModalities: ["image"],
      }),
    ).toBe("image");
    expect(
      classifyZhudongModel("brand-new-voice-v3", {
        outputModalities: ["audio"],
      }),
    ).toBe("audio");
    expect(isChatCapableModel("deepseek-tools-asr")).toBe(false);
    expect(isChatCapableModel("deepseek-v5-pro")).toBe(true);
    expect(getModelCategoryMeta("tool").label).toBe("工具能力");
    expect(getModelCategoryMeta("image").label).toBe("生图");
    expect(getModelCategoryMeta("chat").label).toBe("对话编程");
  });

  it("automatically floats newly added future model versions to the top and drops delisted models immediately", () => {
    const futureDeepSeek = [
      { id: "deepseek-tools-asr", groups: ["deepseek官key"] },
      { id: "deepseek-v4-pro", groups: ["deepseek官key"] },
      { id: "deepseek-v4.1-flash", groups: ["deepseek官key"] },
      { id: "deepseek-v5-flash", groups: ["deepseek官key"] },
      { id: "deepseek-v5-pro", groups: ["deepseek官key"] },
    ] as const;

    const dshFuture = resolveGroupModelOptions({
      app: dsh,
      group: "deepseek官key",
      hasLivePricing: true,
      liveModels: futureDeepSeek,
    });
    expect(dshFuture).toEqual([
      "deepseek-v5-pro",
      "deepseek-v5-flash",
      "deepseek-v4.1-flash",
      "deepseek-v4-pro",
    ]);

    const futureCodex = resolveGroupModelOptions({
      app: codex,
      group: "GPT Ultra Fast",
      hasLivePricing: true,
      liveModels: [
        { id: "gpt-5.6-sol", groups: ["GPT Ultra Fast"] },
        { id: "gpt-6.2-astra", groups: ["GPT Ultra Fast"] },
        { id: "gpt-6.3-astra", groups: ["GPT Ultra Fast"] },
        { id: "gpt-6.4-astra", groups: ["GPT Ultra Fast"] },
      ],
    });
    expect(futureCodex[0]).toBe("gpt-6.4-astra");

    const futureClaude = resolveGroupModelOptions({
      app: claude,
      group: "Claude Code官方纯血max-可外接",
      hasLivePricing: true,
      liveModels: [
        { id: "claude-haiku-5-5", groups: ["Claude Code官方纯血max-可外接"] },
        { id: "claude-sonnet-5-5", groups: ["Claude Code官方纯血max-可外接"] },
        { id: "claude-opus-5-5", groups: ["Claude Code官方纯血max-可外接"] },
        { id: "claude-sonnet-6", groups: ["Claude Code官方纯血max-可外接"] },
      ],
    });
    expect(futureClaude[0]).toBe("claude-sonnet-6");

    const futureGlm = resolveGroupModelOptions({
      app: workbuddy,
      group: "GLM",
      hasLivePricing: true,
      liveModels: [
        { id: "glm-5.2", groups: ["GLM"] },
        { id: "glm-5.3-flash", groups: ["GLM"] },
        { id: "glm-5.4", groups: ["GLM"] },
        { id: "glm-5.5", groups: ["GLM"] },
      ],
    });
    expect(futureGlm[0]).toBe("glm-5.5");

    // When a model is delisted on live server, it disappears immediately (never resurrected from fallback)
    const afterDelist = resolveGroupModelOptions({
      app: workbuddy,
      group: "GLM",
      hasLivePricing: true,
      liveModels: [{ id: "glm-5.5", groups: ["GLM"] }],
    });
    expect(afterDelist).toEqual(["glm-5.5"]);
    expect(afterDelist).not.toContain("glm-5.4");
  });

  it("dynamically adapts recommended groups for newly added/renamed server groups and excludes non-chat/delisted groups", () => {
    const liveGroups = [
      {
        name: "DeepSeek-V5 旗舰专线",
        platform: "deepseek",
        usable: true,
        models: [
          { id: "deepseek-v5-pro", groups: ["DeepSeek-V5 旗舰专线"] },
          { id: "deepseek-tools-asr", groups: ["DeepSeek-V5 旗舰专线"] },
        ],
      },
      {
        name: "Claude 6 纯血",
        platform: "anthropic",
        usable: true,
        models: [{ id: "claude-sonnet-6", groups: ["Claude 6 纯血"] }],
      },
      {
        name: "GPT-6.4 极速专线",
        platform: "openai",
        usable: true,
        models: [{ id: "gpt-6.4-astra", groups: ["GPT-6.4 极速专线"] }],
      },
      {
        name: "无审查国模",
        platform: "openai",
        usable: true,
        models: [
          { id: "deepseek-v4.1-flash-abliterated", groups: ["无审查国模"] },
          { id: "glm-5.3-abliterated", groups: ["无审查国模"] },
        ],
      },
      {
        name: "GPT生图",
        platform: "openai",
        billingType: "per_call",
        usable: true,
        models: [
          {
            id: "gpt-image-2.6-sunburst",
            groups: ["GPT生图"],
            outputModalities: ["image"],
          },
        ],
      },
      {
        name: "已下架旧分组",
        platform: "deepseek",
        usable: false,
        models: [{ id: "deepseek-v4.1-flash", groups: ["已下架旧分组"] }],
      },
    ];

    const dshRec = resolveAppRecommendedGroups({
      app: dsh,
      liveGroups,
      hasLiveGroups: true,
    });
    expect(dshRec).toContain("DeepSeek-V5 旗舰专线");
    expect(dshRec).toContain("无审查国模");
    expect(dshRec).not.toContain("GPT生图");
    expect(dshRec).not.toContain("已下架旧分组");
    expect(dshRec).not.toContain("deepseek"); // delisted from liveGroups

    const claudeRec = resolveAppRecommendedGroups({
      app: claude,
      liveGroups,
      hasLiveGroups: true,
    });
    expect(claudeRec).toEqual(["Claude 6 纯血"]);

    const codexRec = resolveAppRecommendedGroups({
      app: codex,
      liveGroups,
      hasLiveGroups: true,
    });
    expect(codexRec).toEqual(["GPT-6.4 极速专线"]);
    expect(codexRec).not.toContain("无审查国模");
    expect(codexRec).not.toContain("GPT生图");

    const wbRec = resolveAppRecommendedGroups({
      app: workbuddy,
      liveGroups,
      hasLiveGroups: true,
    });
    expect(wbRec).toContain("无审查国模");
    expect(wbRec).toContain("DeepSeek-V5 旗舰专线");
    expect(wbRec).toContain("Claude 6 纯血");
    expect(wbRec).toContain("GPT-6.4 极速专线");
    expect(wbRec).not.toContain("GPT生图");
  });

  it("formats subscription, per-call, peak-valley, and personal discount group ratio badges accurately", () => {
    expect(
      formatGroupRatioText({
        rateMultiplier: 1,
        billingType: "subscription",
        isSubscription: true,
        billingLabel: "套餐不限量",
        ratioLabel: "套餐专属",
      }),
    ).toBe("套餐不限量");

    expect(
      formatGroupRatioText({
        rateMultiplier: 1,
        subscriptionType: "subscription",
      }),
    ).toBe("套餐不限量");

    expect(
      formatGroupRatioText({
        rateMultiplier: 1,
        billingType: "per_call",
        billingLabel: "单张 ¥0.05-0.07",
      }),
    ).toBe("单张 ¥0.05-0.07");

    expect(
      formatGroupRatioText({
        ratio: 0.35,
        effectiveMultiplier: 0.35,
        ratioLabel: "当前低谷 0.35x",
      }),
    ).toBe("当前低谷 0.35x");

    expect(
      formatGroupRatioText({
        ratio: 0.7,
        userRateMultiplier: 0.25,
      }),
    ).toBe("0.25x");
  });
});

describe("computeEffectiveModelPrice", () => {
  const groupRatioMap = new Map(
    ZHUDONG_FALLBACK_GROUPS.map((g) => [g.name, g.numericRatio]),
  );

  const getModel = (id: string) => {
    const found = ZHUDONG_FALLBACK_MODELS.find((m) => m.id === id);
    if (!found) throw new Error(`Missing fallback model: ${id}`);
    return found;
  };

  it("multiplies 1.0x base prices by commercial group ratios (0.12x, 0.18x, 0.22x, 0.32x, 0.70x, 1.38x)", () => {
    // 0.12x deepseek
    expect(
      computeEffectiveModelPrice(
        getModel("deepseek-v4.1-flash"),
        "deepseek",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 0.24,
      outPrice: 0.96,
      cacheReadPrice: 0.0048,
      ratio: 0.12,
      appliedGroupName: "deepseek",
    });

    // 0.18x MiniMax科研分组
    expect(
      computeEffectiveModelPrice(
        getModel("MiniMax-M4"),
        "MiniMax科研分组",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 0.9,
      outPrice: 3.6,
      cacheReadPrice: 0.054,
      ratio: 0.18,
      appliedGroupName: "MiniMax科研分组",
    });

    // 0.22x GPT Ultra Fast
    expect(
      computeEffectiveModelPrice(
        getModel("gpt-6.3-astra"),
        "GPT Ultra Fast",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 1.76,
      outPrice: 8.8,
      cacheReadPrice: 0.088,
      ratio: 0.22,
      appliedGroupName: "GPT Ultra Fast",
    });

    // 0.32x Claude Kiro 正价满智商
    expect(
      computeEffectiveModelPrice(
        getModel("claude-sonnet-5-5"),
        "Claude Kiro 正价满智商",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 0.64,
      outPrice: 3.2,
      cacheReadPrice: 0.032,
      ratio: 0.32,
      appliedGroupName: "Claude Kiro 正价满智商",
    });

    // 0.70x deepseek官key
    expect(
      computeEffectiveModelPrice(
        getModel("deepseek-v4-pro"),
        "deepseek官key",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 6.3,
      outPrice: 18.9,
      cacheReadPrice: 0.21,
      ratio: 0.7,
      appliedGroupName: "deepseek官key",
    });

    // 1.38x Claude Code官方纯血max-可外接
    expect(
      computeEffectiveModelPrice(
        getModel("claude-fable-5-2"),
        "Claude Code官方纯血max-可外接",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 11.04,
      outPrice: 55.2,
      cacheReadPrice: 0.276,
      ratio: 1.38,
      appliedGroupName: "Claude Code官方纯血max-可外接",
    });

    // 1.00x 无审查国模
    expect(
      computeEffectiveModelPrice(
        getModel("deepseek-v4.1-flash-abliterated"),
        "无审查国模",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 1.32,
      outPrice: 5.4,
      cacheReadPrice: 0.72,
      ratio: 1,
      appliedGroupName: "无审查国模",
    });
  });

  it("picks the lowest positive commercial ratio when groupFilter is 全部", () => {
    expect(
      computeEffectiveModelPrice(
        getModel("deepseek-v4.1-flash"),
        "全部",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 0.24,
      outPrice: 0.96,
      cacheReadPrice: 0.0048,
      ratio: 0.12,
      appliedGroupName: "deepseek",
    });

    expect(
      computeEffectiveModelPrice(
        getModel("claude-opus-5-5"),
        "全部",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 1.28,
      outPrice: 6.4,
      cacheReadPrice: 0.064,
      ratio: 0.32,
      appliedGroupName: "Claude Kiro 正价满智商",
    });

    expect(
      computeEffectiveModelPrice(
        getModel("gpt-6.2-sol"),
        "全部",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 0.32,
      outPrice: 1.6,
      cacheReadPrice: 0.016,
      ratio: 0.16,
      appliedGroupName: "ChatGPTpro",
    });
  });

  it("returns included (套餐内不计费) for 0x subscription card groups", () => {
    expect(
      computeEffectiveModelPrice(
        getModel("deepseek-v4.1-flash"),
        "deepseek不限量卡专属",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "included",
      ratio: 0,
      ratioLabel: "套餐内不计费",
      appliedGroupName: "deepseek不限量卡专属",
    });

    expect(
      computeEffectiveModelPrice(
        {
          groups: ["deepseek不限量科研卡专属"],
          billing: "token",
          inPrice: 2,
          outPrice: 8,
        },
        "全部",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "included",
      ratio: 0,
      ratioLabel: "套餐内不计费",
      appliedGroupName: "deepseek不限量科研卡专属",
    });
  });

  it("computes exact per_call prices for 诛冬 and gpt-image-2.5", () => {
    expect(
      computeEffectiveModelPrice(getModel("诛冬"), "全部", groupRatioMap),
    ).toEqual({
      mode: "per_call",
      unitPrice: 0.005,
      ratio: 1,
      appliedGroupName: "诛冬重型科研",
    });

    expect(
      computeEffectiveModelPrice(
        getModel("gpt-image-2.5"),
        "GPT生图",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "per_call",
      unitPrice: 0.08025,
      ratio: 1,
      appliedGroupName: "GPT生图",
    });
  });
});

describe("deriveCodexCatalogExtraModels & Sub2API URLs", () => {
  it("puts selected gpt-6.3-astra first and includes all compatible group GPT models", () => {
    const groupOptions = resolveGroupModelOptions({
      app: codex,
      group: "GPT Ultra Fast",
      hasLivePricing: false,
      liveModels: null,
    });
    const catalogModels = deriveCodexCatalogExtraModels(
      "gpt-6.3-astra",
      groupOptions,
    );
    expect(catalogModels[0]).toBe("gpt-6.3-astra");
    expect(catalogModels).toContain("gpt-6.2-astra");
    expect(catalogModels).toContain("gpt-6.2-sol");
    expect(catalogModels).toContain("gpt-6.1-sol");
    expect(catalogModels).toContain("gpt-5.6-sol");
    expect(new Set(catalogModels).size).toBe(catalogModels.length);
  });

  it("filters out image-only, tool-only, and cross-protocol models when building Codex catalog", () => {
    const defaultOptions = [
      "gpt-6.3-astra",
      "gpt-6.2-sol",
      "gpt-image-2.6-sunburst",
      "deepseek-tools-asr",
      "deepseek-tools-fetch",
      "claude-sonnet-5-5",
      "deepseek-v4.1-flash",
      "gpt-5.6-sol",
    ];
    expect(
      deriveCodexCatalogExtraModels("gpt-6.3-astra", defaultOptions),
    ).toEqual(["gpt-6.3-astra", "gpt-6.2-sol", "gpt-5.6-sol"]);

    expect(
      deriveCodexCatalogExtraModels("claude-sonnet-5-5", [
        "claude-sonnet-5-5",
        "claude-opus-5-5",
        "gpt-6.3-astra",
      ]),
    ).toEqual(["claude-sonnet-5-5", "claude-opus-5-5"]);
  });

  it("exposes native Sub2API console URLs without deprecated new-api routes", () => {
    expect(ZHUDONG_SITE_URLS.login).toBe("https://zdai.xyz/login");
    expect(ZHUDONG_SITE_URLS.register).toBe("https://zdai.xyz/register");
    expect(ZHUDONG_SITE_URLS.forgotPassword).toBe(
      "https://zdai.xyz/forgot-password",
    );
    expect(ZHUDONG_SITE_URLS.purchase).toBe("https://zdai.xyz/purchase");
    expect(ZHUDONG_SITE_URLS.keys).toBe("https://zdai.xyz/keys");
    expect(ZHUDONG_SITE_URLS.profile).toBe("https://zdai.xyz/profile");
    expect(ZHUDONG_SITE_URLS.subscriptions).toBe(
      "https://zdai.xyz/subscriptions",
    );
    expect(ZHUDONG_SITE_URLS.usage).toBe("https://zdai.xyz/usage");
    expect(ZHUDONG_SITE_URLS.modelPlaza).toBe("https://zdai.xyz/model-plaza");
    expect(ZHUDONG_SITE_URLS.monitor).toBe("https://zdai.xyz/monitor");
    expect(ZHUDONG_SITE_URLS.affiliate).toBe("https://zdai.xyz/affiliate");
    expect(ZHUDONG_SITE_URLS.keyUsage).toBe("https://zdai.xyz/key-usage");

    for (const url of Object.values(ZHUDONG_SITE_URLS)) {
      expect(url).not.toContain("/console/");
      expect(url).not.toContain("/sign-in");
    }

    expect(buildZhudongSiteUrl("https://zdai.xyz/", "purchase")).toBe(
      "https://zdai.xyz/purchase",
    );
    expect(buildZhudongSiteUrl(null, "/monitor")).toBe(
      "https://zdai.xyz/monitor",
    );

    // Protocol & path injection hardening
    expect(buildZhudongSiteUrl("javascript:alert(1)", "/monitor")).toBe(
      "https://zdai.xyz/monitor",
    );
    expect(buildZhudongSiteUrl("https://user:pass@zdai.xyz", "/keys")).toBe(
      "https://zdai.xyz/keys",
    );
    expect(
      buildZhudongSiteUrl("https://zdai.xyz", "//evil.example/phish"),
    ).toBe("https://zdai.xyz");
    expect(
      buildZhudongSiteUrl("https://zdai.xyz", "/\\evil.example/phish"),
    ).toBe("https://zdai.xyz");
    expect(buildZhudongSiteUrl("https://zdai.xyz/sub/", "/monitor")).toBe(
      "https://zdai.xyz/sub/monitor",
    );
    expect(buildZhudongSiteUrl("https://zdai.xyz/sub", "../../escape")).toBe(
      "https://zdai.xyz/sub",
    );
    expect(buildZhudongSiteUrl("https://zdai.xyz", "javascript:alert(1)")).toBe(
      "https://zdai.xyz",
    );

    // External URL resolver
    expect(
      resolveZhudongExternalUrl(
        "/docs/guide",
        "https://zdai.xyz",
        "https://zdai.xyz/docs",
      ),
    ).toBe("https://zdai.xyz/docs/guide");
    expect(
      resolveZhudongExternalUrl(
        "https://docs.zdai.xyz/v2",
        "https://zdai.xyz",
        "https://zdai.xyz/docs",
      ),
    ).toBe("https://docs.zdai.xyz/v2");
    expect(
      resolveZhudongExternalUrl(
        "javascript:alert(1)",
        "https://zdai.xyz",
        "https://zdai.xyz/docs",
      ),
    ).toBe("https://zdai.xyz/docs");
    expect(
      resolveZhudongExternalUrl(
        "file:///etc/passwd",
        "https://zdai.xyz",
        "https://zdai.xyz/docs",
      ),
    ).toBe("https://zdai.xyz/docs");
    expect(
      resolveZhudongExternalUrl(
        "//evil.example/docs",
        "https://zdai.xyz",
        "https://zdai.xyz/docs",
      ),
    ).toBe("https://zdai.xyz/docs");

    // Strict payment URL & QR image source validation
    expect(isSafeZhudongPaymentUrl("https://pay.zdai.xyz/submit?id=1")).toBe(
      true,
    );
    expect(isSafeZhudongPaymentUrl("http://pay.zdai.xyz/submit?id=1")).toBe(
      false,
    );
    expect(
      isSafeZhudongPaymentUrl("https://user:pass@pay.zdai.xyz/submit"),
    ).toBe(false);
    expect(isSafeZhudongPaymentUrl("javascript:alert(1)")).toBe(false);
    expect(
      isSafeZhudongPaymentUrl("data:text/html,<script>alert(1)</script>"),
    ).toBe(false);

    expect(isSafeQrImageSource("data:image/png;base64,iVBORw0KGgo=")).toBe(
      true,
    );
    expect(isSafeQrImageSource("https://pay.zdai.xyz/qr/123.png?t=1")).toBe(
      true,
    );
    expect(
      isSafeQrImageSource("data:image/svg+xml;base64,PHN2Zz48L3N2Zz4="),
    ).toBe(false);
    expect(isSafeQrImageSource("http://pay.zdai.xyz/qr/123.png")).toBe(false);
    expect(isSafeQrImageSource("https://pay.zdai.xyz/qr/123.svg")).toBe(false);
    expect(
      isSafeQrImageSource("https://user:pass@pay.zdai.xyz/qr/123.png"),
    ).toBe(false);
  });
});
