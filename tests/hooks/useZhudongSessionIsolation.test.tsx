import { act, renderHook } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ZhudongSessionSnapshot } from "@/lib/api/zhudong";

const apiMocks = vi.hoisted(() => ({
  refreshProfile: vi.fn<() => Promise<ZhudongSessionSnapshot>>(),
  logout: vi.fn<() => Promise<ZhudongSessionSnapshot>>(),
  getSession: vi.fn<() => Promise<ZhudongSessionSnapshot>>(),
}));

vi.mock("@/lib/api/zhudong", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api/zhudong")>();
  return {
    ...actual,
    zhudongApi: {
      ...actual.zhudongApi,
      refreshProfile: apiMocks.refreshProfile,
      logout: apiMocks.logout,
      getSession: apiMocks.getSession,
    },
  };
});

vi.mock("@/lib/windowActivity", () => ({
  subscribeWindowFocus: () => () => undefined,
}));

import {
  useZhudongAutoSync,
  useZhudongLogout,
  zhudongKeys,
} from "@/hooks/useZhudong";

function makeSession(
  overrides: Partial<ZhudongSessionSnapshot> = {},
): ZhudongSessionSnapshot {
  return {
    authenticated: true,
    authMode: "password_jwt",
    baseUrl: "https://zdai.xyz",
    quotaPerUnit: 1,
    user: {
      id: 101,
      username: "alice",
      displayName: "Alice",
      email: "alice@example.com",
      role: "user",
      group: "default",
      allowedGroups: [1],
      balance: 99.5,
      totalRecharged: 100,
      concurrency: 100,
      quota: 99,
      usedQuota: 0,
      quotaCny: 99.5,
      usedQuotaCny: 0.5,
      requestCount: 1,
      affCode: "",
      status: 1,
      statusText: "active",
    },
    quickApiKeyMasked: null,
    quickKeyGroup: null,
    quickKeyLabel: null,
    lastSyncedAt: 1_000,
    autoSyncEnabled: true,
    allowApiKeyWrite: true,
    legacyPatDeprecated: false,
    personalApiKeyPrefix: null,
    ...overrides,
  };
}

describe("useZhudong session isolation & refresh-vs-logout race protection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("prevents an in-flight silent profile refresh from resurrecting a logged-out session and clears sensitive caches", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    const loggedInSession = makeSession();
    const loggedOutSession = makeSession({
      authenticated: false,
      authMode: null,
      user: null,
      allowApiKeyWrite: false,
    });

    // Seed account A caches including tokenModelLimits, paymentOrder, and personalized pricing
    queryClient.setQueryData(zhudongKeys.session, loggedInSession);
    queryClient.setQueryData(zhudongKeys.tokenModelLimits(7), {
      enabled: true,
      models: ["claude-sonnet-5-5"],
    });
    queryClient.setQueryData(zhudongKeys.paymentOrder(55), {
      orderId: 55,
      outTradeNo: "ZD-SECRET-ORDER",
      status: "PENDING",
    });
    queryClient.setQueryData(zhudongKeys.pricing, {
      source: "live",
      groups: [{ name: "vip", userRateMultiplier: 0.15 }],
      models: [],
    });

    let resolveRefresh!: (snap: ZhudongSessionSnapshot) => void;
    apiMocks.refreshProfile.mockImplementationOnce(
      () =>
        new Promise<ZhudongSessionSnapshot>((resolve) => {
          resolveRefresh = resolve;
        }),
    );
    apiMocks.logout.mockResolvedValueOnce(loggedOutSession);

    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );

    // Mount auto-sync (triggers startup silent refresh because lastSyncedAt is stale)
    // and logout mutation hook together
    const { result } = renderHook(
      () => {
        useZhudongAutoSync(loggedInSession);
        return useZhudongLogout();
      },
      { wrapper },
    );

    expect(apiMocks.refreshProfile).toHaveBeenCalledTimes(1);

    // User logs out while silent refresh is still in-flight
    await act(async () => {
      await result.current.mutateAsync();
    });

    // All sensitive caches must be evicted on logout
    expect(queryClient.getQueryData(zhudongKeys.session)).toEqual(
      loggedOutSession,
    );
    expect(
      queryClient.getQueryData(zhudongKeys.tokenModelLimits(7)),
    ).toBeUndefined();
    expect(
      queryClient.getQueryData(zhudongKeys.paymentOrder(55)),
    ).toBeUndefined();
    expect(queryClient.getQueryData(zhudongKeys.pricing)).toBeUndefined();

    // Now the stale silent refresh resolves with Account A's old session
    await act(async () => {
      resolveRefresh(loggedInSession);
      await Promise.resolve();
      await Promise.resolve();
    });

    // Session MUST remain logged out — never resurrected!
    expect(queryClient.getQueryData(zhudongKeys.session)).toEqual(
      loggedOutSession,
    );
    queryClient.clear();
  });
});
