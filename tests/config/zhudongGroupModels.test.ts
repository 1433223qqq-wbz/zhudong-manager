import { describe, expect, it } from "vitest";
import {
  computeEffectiveModelPrice,
  deriveCodexCatalogExtraModels,
  inspectGroupModelOptions,
  resolveGroupModelOptions,
  ZHUDONG_APP_MAP,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_FALLBACK_MODELS,
  ZHUDONG_QQ_GROUP,
} from "@/config/zhudongCatalog";

const workbuddy = ZHUDONG_APP_MAP.workbuddy!;
const codex = ZHUDONG_APP_MAP.codex!;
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

  it("blocks conflicting out-of-group token modelLimits (e.g. deepseek limits on 诛冬重型科研) instead of leaking deepseek models", () => {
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

  it("matches live DeepSeek, MiniMax, and Zhudong group model catalogs in both online and offline modes", () => {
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

    // Verify offline fallback catalog matches live production rules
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
        group: "0审查deepseek",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["deepseek-v4.1-flash-abliterated"]);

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
        group: "MiniMax官key无限制",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["MiniMax-M4", "sn-minimax-m4"]);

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
    expect(dsh.recommendedGroups).toContain("0审查deepseek");
    expect(dshDesktop.recommendedGroups).toContain("0审查deepseek");
    expect(workbuddy.recommendedGroups).toContain("0审查deepseek");

    expect(ZHUDONG_FALLBACK_GROUPS).toHaveLength(19);
    expect(ZHUDONG_FALLBACK_MODELS).toHaveLength(40);
    expect(
      ZHUDONG_FALLBACK_GROUPS.some((g) => g.name === "ChatGPT【企业】propmax"),
    ).toBe(false);
    expect(
      ZHUDONG_FALLBACK_GROUPS.some((g) => g.name === "GPT Ultra Fast"),
    ).toBe(true);
    expect(
      ZHUDONG_FALLBACK_GROUPS.some((g) => g.name === "0审查deepseek"),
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
    expect(offline).toEqual(["glm-5.3"]);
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
    expect(emptyGroupResult).toEqual(liveModels.map((m) => m.id));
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

  it("multiplies 1.0x base prices by commercial group ratios (0.12x, 0.22x, 0.32x, 0.70x, 1.38x)", () => {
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

    // 1.00x 0审查deepseek
    expect(
      computeEffectiveModelPrice(
        getModel("deepseek-v4.1-flash-abliterated"),
        "0审查deepseek",
        groupRatioMap,
      ),
    ).toEqual({
      mode: "token",
      inPrice: 1.32,
      outPrice: 5.4,
      cacheReadPrice: 0.72,
      ratio: 1,
      appliedGroupName: "0审查deepseek",
    });
  });

  it("picks the lowest positive commercial ratio when groupFilter is 全部", () => {
    // deepseek-v4.1-flash has both 0x subscription groups and 0.12x / 0.18x / 0.70x commercial groups -> prefers 0.12x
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

    // claude-opus-5-5 spans 1.38x / 0.32x / 0.66x -> prefers 0.32x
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

    // gpt-6.2-sol spans 0.22x / 0.20x / 0.16x -> prefers 0.16x (ChatGPTpro)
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

    // A model belonging ONLY to 0x subscription groups also resolves to included under 全部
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

    expect(
      computeEffectiveModelPrice(
        getModel("gpt-image-2.5"),
        "全部",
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

describe("deriveCodexCatalogExtraModels", () => {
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

  it("filters out image-only and cross-protocol models when building Codex catalog for default group", () => {
    const defaultOptions = [
      "gpt-6.3-astra",
      "gpt-6.2-sol",
      "gpt-image-2.6-sunburst",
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

    expect(
      deriveCodexCatalogExtraModels("deepseek-v4.1-flash", [
        "deepseek-v4.1-flash",
        "deepseek-v4-pro",
        "gpt-6.3-astra",
        "claude-sonnet-5-5",
      ]),
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);
  });
});
