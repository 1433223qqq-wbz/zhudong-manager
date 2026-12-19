import { describe, expect, it } from "vitest";
import {
  canWriteKeysWithSession,
  formatCny,
  formatCnyPrecise,
  getAuthModeLabel,
  getSessionBalanceCny,
  isAccountAuthMode,
  isJwtAuthMode,
  isModelPlazaAuthMode,
  isServerPricingSource,
  isSubscriptionGroup,
  parseZhudongError,
  type ZhudongSessionSnapshot,
  type ZhudongUserProfile,
} from "@/lib/api/zhudong";

function makeUser(
  overrides: Partial<ZhudongUserProfile> = {},
): ZhudongUserProfile {
  return {
    id: 42,
    username: "tester",
    displayName: "Tester",
    email: "tester@example.com",
    role: "user",
    group: "default",
    allowedGroups: [1, 2],
    balance: 128.5,
    totalRecharged: 200,
    concurrency: 100,
    quota: 128,
    usedQuota: 71,
    quotaCny: 128.5,
    usedQuotaCny: 71.5,
    requestCount: 150,
    affCode: "AFF1",
    status: 1,
    statusText: "active",
    ...overrides,
  };
}

function makeSession(
  overrides: Partial<ZhudongSessionSnapshot> = {},
): ZhudongSessionSnapshot {
  return {
    authenticated: true,
    authMode: "password_jwt",
    baseUrl: "https://zdai.xyz",
    quotaPerUnit: 1,
    user: makeUser(),
    quickApiKeyMasked: null,
    quickKeyGroup: null,
    quickKeyLabel: null,
    lastSyncedAt: 1_734_000_000,
    autoSyncEnabled: true,
    allowApiKeyWrite: false,
    legacyPatDeprecated: false,
    personalApiKeyPrefix: null,
    ...overrides,
  };
}

describe("Sub2API 1:1 CNY formatting & session balance helpers", () => {
  it("formats native CNY directly without dividing by 500,000", () => {
    expect(formatCny(128.5)).toBe("¥128.50");
    expect(formatCny(0.005, 4)).toBe("¥0.0050");
    expect(formatCny(null)).toBe("¥0.00");
    expect(formatCny(undefined)).toBe("¥0.00");
    expect(formatCny(Number.NaN)).toBe("¥0.00");

    expect(formatCnyPrecise(0.0048)).toBe("¥0.0048");
    expect(formatCnyPrecise(2)).toBe("¥2.00");
    expect(formatCnyPrecise(0.08025)).toBe("¥0.08025");
    expect(formatCnyPrecise(null)).toBe("¥0.00");
  });

  it("reads 1:1 CNY balance directly from session.user.balance and falls back to quotaCny", () => {
    expect(getSessionBalanceCny(makeSession())).toBe(128.5);

    const legacyQuotaSession = makeSession({
      quotaPerUnit: 500_000,
      user: makeUser({
        balance: Number.NaN,
        quotaCny: 66.25,
        quota: 500_000,
      }),
    });
    // Must return native quotaCny directly, never divide by 500_000
    expect(getSessionBalanceCny(legacyQuotaSession)).toBe(66.25);

    expect(getSessionBalanceCny(makeSession({ authenticated: false }))).toBe(
      null,
    );
    expect(getSessionBalanceCny(makeSession({ user: null }))).toBe(null);
    expect(getSessionBalanceCny(null)).toBe(null);
  });
});

describe("Sub2API auth mode & permission helpers", () => {
  it("distinguishes password_jwt, personal_api_key, api_key, and legacy_pat modes accurately", () => {
    expect(isAccountAuthMode("password_jwt")).toBe(true);
    expect(isAccountAuthMode("personal_api_key")).toBe(true);
    expect(isAccountAuthMode("legacy_pat")).toBe(true);
    expect(isAccountAuthMode("api_key")).toBe(false);
    expect(isAccountAuthMode(null)).toBe(false);

    expect(isJwtAuthMode("password_jwt")).toBe(true);
    expect(isJwtAuthMode("personal_api_key")).toBe(false);
    expect(isJwtAuthMode("api_key")).toBe(false);

    // Model plaza is strictly gated to JWT or personal_api_key (uak_)
    expect(isModelPlazaAuthMode("password_jwt")).toBe(true);
    expect(isModelPlazaAuthMode("personal_api_key")).toBe(true);
    expect(isModelPlazaAuthMode("api_key")).toBe(false);
    expect(isModelPlazaAuthMode("legacy_pat")).toBe(false);
    expect(isModelPlazaAuthMode(null)).toBe(false);
  });

  it("evaluates API key write capability based on authMode and allowApiKeyWrite", () => {
    expect(
      canWriteKeysWithSession(makeSession({ authMode: "password_jwt" })),
    ).toBe(true);
    expect(
      canWriteKeysWithSession(
        makeSession({ authMode: "personal_api_key", allowApiKeyWrite: true }),
      ),
    ).toBe(true);
    expect(
      canWriteKeysWithSession(
        makeSession({ authMode: "personal_api_key", allowApiKeyWrite: false }),
      ),
    ).toBe(false);
    expect(canWriteKeysWithSession(makeSession({ authMode: "api_key" }))).toBe(
      false,
    );
    expect(
      canWriteKeysWithSession(makeSession({ authMode: "legacy_pat" })),
    ).toBe(false);
    expect(canWriteKeysWithSession(makeSession({ authenticated: false }))).toBe(
      false,
    );
  });

  it("returns localized Chinese auth mode labels", () => {
    expect(getAuthModeLabel("password_jwt")).toBe("账密会话");
    expect(getAuthModeLabel("personal_api_key")).toBe("个人接口密钥");
    expect(getAuthModeLabel("api_key")).toBe("单 Key 极速");
    expect(getAuthModeLabel("legacy_pat")).toBe("旧版令牌（待升级）");
    expect(getAuthModeLabel(null)).toBe("未登录");
  });
});

describe("parseZhudongError", () => {
  it("parses classified [CODE] prefixes and Retry-After seconds", () => {
    expect(
      parseZhudongError(
        "[RATE_LIMITED] 登录过于频繁，请稍后重试 (Retry-After: 45s)",
      ),
    ).toEqual({
      code: "RATE_LIMITED",
      message: "登录过于频繁，请稍后重试 (Retry-After: 45s)",
      retryAfterSeconds: 45,
      raw: "[RATE_LIMITED] 登录过于频繁，请稍后重试 (Retry-After: 45s)",
    });

    expect(
      parseZhudongError(
        new Error(
          "[PERSONAL_API_KEY_FORBIDDEN] 请前往官网开启 allow_api_key_write",
        ),
      ),
    ).toEqual({
      code: "PERSONAL_API_KEY_FORBIDDEN",
      message: "请前往官网开启 allow_api_key_write",
      retryAfterSeconds: null,
      raw: "[PERSONAL_API_KEY_FORBIDDEN] 请前往官网开启 allow_api_key_write",
    });

    expect(
      parseZhudongError("[SUBSCRIPTION_GROUP_CONFLICT] 该分组已有生效订阅"),
    ).toEqual({
      code: "SUBSCRIPTION_GROUP_CONFLICT",
      message: "该分组已有生效订阅",
      retryAfterSeconds: null,
      raw: "[SUBSCRIPTION_GROUP_CONFLICT] 该分组已有生效订阅",
    });

    expect(parseZhudongError("普通网络错误")).toEqual({
      code: null,
      message: "普通网络错误",
      retryAfterSeconds: null,
      raw: "普通网络错误",
    });

    expect(
      parseZhudongError({
        message: "[INSUFFICIENT_BALANCE] 账户余额不足 (HTTP 400)",
      }),
    ).toEqual({
      code: "INSUFFICIENT_BALANCE",
      message: "账户余额不足 (HTTP 400)",
      retryAfterSeconds: null,
      raw: "[INSUFFICIENT_BALANCE] 账户余额不足 (HTTP 400)",
    });
  });
});

describe("Sub2API live pricing source & subscription group helpers", () => {
  it("treats both live and public_meta as authoritative server pricing sources", () => {
    expect(isServerPricingSource("live")).toBe(true);
    expect(isServerPricingSource("public_meta")).toBe(true);
    expect(isServerPricingSource("fallback")).toBe(false);
    expect(isServerPricingSource("")).toBe(false);
    expect(isServerPricingSource(null)).toBe(false);
    expect(isServerPricingSource(undefined)).toBe(false);
  });

  it("detects subscription-only groups regardless of rate_multiplier=1", () => {
    expect(isSubscriptionGroup({ isSubscription: true })).toBe(true);
    expect(isSubscriptionGroup({ billingType: "subscription" })).toBe(true);
    expect(isSubscriptionGroup({ subscriptionType: "subscription" })).toBe(
      true,
    );
    expect(
      isSubscriptionGroup({
        isSubscription: false,
        billingType: "token",
        subscriptionType: "standard",
      }),
    ).toBe(false);
    expect(isSubscriptionGroup(null)).toBe(false);
    expect(isSubscriptionGroup(undefined)).toBe(false);
  });
});
