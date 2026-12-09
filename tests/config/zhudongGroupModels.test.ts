import { describe, expect, it } from "vitest";
import {
  resolveGroupModelOptions,
  ZHUDONG_APP_MAP,
  ZHUDONG_FALLBACK_GROUPS,
  ZHUDONG_FALLBACK_MODELS,
} from "@/config/zhudongCatalog";

const workbuddy = ZHUDONG_APP_MAP.workbuddy!;
const codex = ZHUDONG_APP_MAP.codex!;
const dsh = ZHUDONG_APP_MAP.dsh!;

const liveModels = [
  { id: "诛冬", groups: ["诛冬重型科研"] },
  { id: "gpt-6.2-sol", groups: ["ChatGPTpro", "ChatGPT【企业】pro"] },
  { id: "gpt-6.2-astra", groups: ["ChatGPTpro", "ChatGPT【企业】pro"] },
  { id: "deepseek-v4-pro", groups: ["deepseek官key"] },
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

describe("resolveGroupModelOptions", () => {
  it("never mixes other groups' models into a single-model group like 诛冬重型科研", () => {
    const result = resolveGroupModelOptions({
      app: workbuddy,
      group: "诛冬重型科研",
      hasLivePricing: true,
      liveModels,
    });
    expect(result).toEqual(["诛冬"]);
  });

  it("exposes only deepseek-v4.1-flash for deepseek / deepseek科研 and both models for deepseek官key", () => {
    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek",
        hasLivePricing: true,
        liveModels,
      }),
    ).toEqual(["deepseek-v4.1-flash"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek科研",
        hasLivePricing: true,
        liveModels,
      }),
    ).toEqual(["deepseek-v4.1-flash"]);

    expect(
      resolveGroupModelOptions({
        app: dsh,
        group: "deepseek官key",
        hasLivePricing: true,
        liveModels,
      }),
    ).toEqual(["deepseek-v4.1-flash", "deepseek-v4-pro"]);

    // Also verify offline fallback catalog matches live production rules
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

    expect(ZHUDONG_FALLBACK_GROUPS).toHaveLength(18);
    expect(ZHUDONG_FALLBACK_MODELS).toHaveLength(37);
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

  it("returns empty list instead of cross-group live models when a dedicated group has 0 live models", () => {
    const result = resolveGroupModelOptions({
      app: workbuddy,
      group: "已下架专属分组",
      hasLivePricing: true,
      liveModels,
    });
    expect(result).toEqual([]);
  });

  it("still honors token modelLimits when a dedicated group has 0 live models", () => {
    const result = resolveGroupModelOptions({
      app: workbuddy,
      group: "空专属分组",
      token: {
        modelLimitsEnabled: true,
        modelLimits: "custom-model-a, custom-model-b",
      },
      hasLivePricing: true,
      liveModels,
    });
    expect(result).toEqual(["custom-model-a", "custom-model-b"]);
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
