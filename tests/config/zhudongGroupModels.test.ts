import { describe, expect, it } from "vitest";
import {
  inspectGroupModelOptions,
  resolveGroupModelOptions,
  ZHUDONG_APP_MAP,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_FALLBACK_MODELS,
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
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek科研",
        hasLivePricing: false,
        liveModels: null,
      }),
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);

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

    expect(ZHUDONG_FALLBACK_GROUPS).toHaveLength(18);
    expect(ZHUDONG_FALLBACK_MODELS).toHaveLength(38);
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
