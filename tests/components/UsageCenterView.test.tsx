import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  UsageCenterView,
  buildLogCacheTooltip,
  formatLogCacheHitRate,
  isSubscriptionUsageLog,
} from "@/components/zhudong/UsageCenterView";
import type {
  Sub2UsageSnapshot,
  ZhudongGroupInfo,
  ZhudongLogItem,
  ZhudongLogsPage,
  ZhudongLogsQuery,
} from "@/lib/api/zhudong";

const mockState = vi.hoisted(() => ({
  logsPage: null as ZhudongLogsPage | null,
  usageSnapshot: null as Sub2UsageSnapshot | null,
  pricingGroups: [] as ZhudongGroupInfo[],
  lastLogsQuery: undefined as ZhudongLogsQuery | undefined,
}));

vi.mock("@/hooks/useZhudong", () => ({
  useZhudongSession: () => ({
    data: {
      authenticated: true,
      authMode: "password_jwt",
      baseUrl: "https://zdai.xyz",
      user: { id: 1, username: "alice", balance: 120.5, quotaCny: 120.5 },
    },
  }),
  useZhudongUsageSnapshot: () => ({
    data: mockState.usageSnapshot,
    isLoading: false,
    isFetching: false,
    isError: false,
    error: null,
    refetch: vi.fn(),
  }),
  useZhudongLogs: (query?: ZhudongLogsQuery) => {
    mockState.lastLogsQuery = query;
    return {
      data: mockState.logsPage,
      isLoading: false,
      isFetching: false,
      isError: false,
      isPlaceholderData: false,
      error: null,
      refetch: vi.fn(),
    };
  },
  useZhudongPricing: () => ({
    data:
      mockState.pricingGroups.length > 0
        ? { source: "live", groups: mockState.pricingGroups, models: [] }
        : undefined,
    isLoading: false,
    isFetching: false,
    isError: false,
  }),
  useZhudongQuickKeyBilling: () => ({
    data: undefined,
    isLoading: false,
    isFetching: false,
    isError: false,
    refetch: vi.fn(),
  }),
}));

describe("UsageCenterView per-call cache hit rate", () => {
  beforeEach(() => {
    mockState.logsPage = null;
    mockState.usageSnapshot = null;
    mockState.pricingGroups = [];
    mockState.lastLogsQuery = undefined;
  });

  it("formats cache hit rates without rounding 99.96% up to 100%", () => {
    expect(formatLogCacheHitRate(null)).toBe("—");
    expect(formatLogCacheHitRate(undefined)).toBe("—");
    expect(formatLogCacheHitRate(0)).toBe("0.0%");
    expect(formatLogCacheHitRate(0.9234)).toBe("92.3%");
    expect(formatLogCacheHitRate(0.9996)).toBe("99.9%");
    expect(formatLogCacheHitRate(1)).toBe("100%");
  });

  it("builds detailed tooltip for cache breakdown", () => {
    expect(
      buildLogCacheTooltip({
        cacheHitRate: 0.923,
        cacheReadTokens: 12000,
        cacheCreationTokens: 750,
        totalInputTokens: 13000,
      }),
    ).toBe("缓存读取 12,000 / 总输入 13,000 · 缓存写入 750");

    expect(
      buildLogCacheTooltip({
        cacheHitRate: 0,
        cacheReadTokens: 0,
        cacheCreationTokens: 0,
        totalInputTokens: 5000,
      }),
    ).toBe("缓存读取 0 / 总输入 5,000");

    expect(
      buildLogCacheTooltip({
        cacheHitRate: null,
        cacheReadTokens: 0,
        cacheCreationTokens: 0,
        totalInputTokens: 0,
      }),
    ).toBeUndefined();
  });

  it("renders the cache hit rate column and token cache breakdown for each call", () => {
    const items: ZhudongLogItem[] = [
      {
        id: 1,
        createdAt: 1_733_300_100,
        logType: 2,
        modelName: "claude-sonnet-4-6",
        tokenName: "cc-main",
        group: "Claude Code官方纯血max-可外接",
        promptTokens: 250,
        completionTokens: 600,
        quota: 100_000,
        costCny: 0.2,
        useTime: 5,
        isStream: true,
        content: "",
        cacheReadTokens: 12_000,
        cacheCreationTokens: 750,
        totalInputTokens: 13_000,
        cacheHitRate: 12_000 / 13_000,
      },
      {
        id: 2,
        createdAt: 1_733_300_200,
        logType: 2,
        modelName: "gpt-5.4",
        tokenName: "codex",
        group: "ChatGPTpro",
        promptTokens: 5_000,
        completionTokens: 200,
        quota: 25_000,
        costCny: 0.05,
        useTime: 2,
        isStream: true,
        content: "",
        cacheReadTokens: 0,
        cacheCreationTokens: 0,
        totalInputTokens: 5_000,
        cacheHitRate: 0,
      },
      {
        id: 3,
        createdAt: 1_733_300_300,
        logType: 1,
        modelName: "",
        tokenName: "",
        group: "",
        promptTokens: 0,
        completionTokens: 0,
        quota: 500_000,
        costCny: 1.0,
        useTime: 0,
        isStream: false,
        content: "充值",
        cacheReadTokens: 0,
        cacheCreationTokens: 0,
        totalInputTokens: 0,
        cacheHitRate: null,
      },
    ];

    mockState.logsPage = {
      items,
      total: 3,
      page: 1,
      pageSize: 20,
      summary: {
        totalCny: 1.25,
        totalPromptTokens: 5250,
        totalCompletionTokens: 800,
        totalRequests: 3,
        periodCny: 1.25,
        periodTokens: 6050,
        isPeriodAggregate: true,
      },
    };

    render(<UsageCenterView onOpenLogin={vi.fn()} onOpenRouting={vi.fn()} />);

    expect(screen.getByText("缓存率")).toBeInTheDocument();

    const rows = screen.getAllByRole("row");
    // rows[0] is header, rows[1..3] are data rows
    expect(within(rows[1]).getByText("92.3%")).toBeInTheDocument();
    expect(within(rows[1]).getByText("缓存↓ 12,000")).toBeInTheDocument();
    expect(within(rows[1]).getByText("↑ 750")).toBeInTheDocument();
    expect(
      within(rows[1]).getByTitle(
        "缓存读取 12,000 / 总输入 13,000 · 缓存写入 750",
      ),
    ).toBeInTheDocument();

    expect(within(rows[2]).getByText("0.0%")).toBeInTheDocument();
    expect(
      within(rows[2]).getByTitle("缓存读取 0 / 总输入 5,000"),
    ).toBeInTheDocument();

    // Non-call topup row shows "—" for cache hit rate, green 充值 badge, and +¥ amount
    const row3Cells = within(rows[3]).getAllByRole("cell");
    expect(row3Cells[1]).toHaveTextContent("充值");
    expect(row3Cells[4]).toHaveTextContent("—");
    expect(row3Cells[6]).toHaveTextContent("+¥1.0000");
  });

  it("renders distinct badges for admin, system, and error log types", () => {
    mockState.logsPage = {
      items: [
        {
          id: 10,
          createdAt: 1_733_300_400,
          logType: 3,
          modelName: "",
          tokenName: "",
          group: "",
          promptTokens: 0,
          completionTokens: 0,
          quota: 0,
          costCny: 0,
          useTime: 0,
          isStream: false,
          content: "管理员调整配额",
        },
        {
          id: 11,
          createdAt: 1_733_300_500,
          logType: 4,
          modelName: "",
          tokenName: "",
          group: "",
          promptTokens: 0,
          completionTokens: 0,
          quota: 0,
          costCny: 0,
          useTime: 0,
          isStream: false,
          content: "系统通知",
        },
        {
          id: 12,
          createdAt: 1_733_300_600,
          logType: 5,
          modelName: "claude-sonnet-5-5",
          tokenName: "cc-main",
          group: "Claude Kiro 正价满智商",
          promptTokens: 0,
          completionTokens: 0,
          quota: 0,
          costCny: 0,
          useTime: 0,
          isStream: false,
          content: "upstream error",
        },
      ],
      total: 3,
      page: 1,
      pageSize: 20,
      summary: {
        totalCny: 0,
        totalPromptTokens: 0,
        totalCompletionTokens: 0,
        totalRequests: 3,
        periodCny: 0,
        periodTokens: 0,
        isPeriodAggregate: true,
      },
    };

    render(<UsageCenterView onOpenLogin={vi.fn()} onOpenRouting={vi.fn()} />);

    const rows = screen.getAllByRole("row");
    expect(within(rows[1]).getByText("管理")).toBeInTheDocument();
    expect(within(rows[1]).getAllByRole("cell")[6]).toHaveTextContent("—");
    expect(within(rows[2]).getByText("系统")).toBeInTheDocument();
    expect(within(rows[3]).getByText("错误")).toBeInTheDocument();
    expect(within(rows[3]).getByText("claude-sonnet-5-5")).toBeInTheDocument();
  });

  it("classifies subscription billing vs explicit wallet balance overflow accurately", () => {
    const subGroups = new Set(["deepseek不限量科研卡专属"]);
    expect(
      isSubscriptionUsageLog(
        { billingType: "subscription", group: "deepseek不限量科研卡专属" },
        subGroups,
      ),
    ).toBe(true);
    expect(
      isSubscriptionUsageLog(
        { billingType: "1", group: "deepseek不限量科研卡专属" },
        subGroups,
      ),
    ).toBe(true);
    // Explicit wallet balance (overflow) must NOT be overridden by group name
    expect(
      isSubscriptionUsageLog(
        {
          billingType: "balance",
          subscriptionId: 42,
          group: "deepseek不限量科研卡专属",
        },
        subGroups,
      ),
    ).toBe(false);
    expect(
      isSubscriptionUsageLog(
        { billingType: "0", group: "deepseek不限量科研卡专属" },
        subGroups,
      ),
    ).toBe(false);
    // Missing billingType falls back to subscriptionId / live subscription group
    expect(
      isSubscriptionUsageLog({
        billingType: "",
        subscriptionId: 12,
        group: "",
      }),
    ).toBe(true);
    expect(
      isSubscriptionUsageLog(
        { billingType: "", group: "deepseek不限量科研卡专属" },
        subGroups,
      ),
    ).toBe(true);
    expect(
      isSubscriptionUsageLog(
        { billingType: "", group: "deepseek科研" },
        subGroups,
      ),
    ).toBe(false);
  });

  it("renders subscription-billed calls as 套餐免扣 ¥0.00 with equivalent reference cost and supports billing filter", () => {
    mockState.logsPage = {
      items: [
        {
          id: 9001,
          createdAt: 1_797_976_416,
          logType: 2,
          modelName: "deepseek-v4.1-flash",
          tokenName: "deepseek不限量科研卡专属",
          group: "deepseek不限量科研卡专属",
          promptTokens: 667,
          completionTokens: 497,
          quota: 0,
          costCny: 0,
          actualCostCny: 0.0264,
          totalCostCny: 0.0264,
          billingType: "subscription",
          billingMode: "token",
          subscriptionId: 42,
          useTime: 14,
          durationMs: 13_800,
          isStream: true,
          content: "",
          cacheReadTokens: 527_360,
          cacheCreationTokens: 0,
          totalInputTokens: 528_027,
          cacheHitRate: 527_360 / 528_027,
        },
        {
          id: 9002,
          createdAt: 1_797_976_405,
          logType: 2,
          modelName: "deepseek-v4.1-flash",
          tokenName: "deepseek不限量科研卡专属",
          group: "deepseek不限量科研卡专属",
          promptTokens: 477,
          completionTokens: 1017,
          quota: 0,
          costCny: 0,
          actualCostCny: 0.0266,
          totalCostCny: 0.0266,
          billingType: "subscription",
          billingMode: "token",
          subscriptionId: 42,
          useTime: 31,
          durationMs: 30_700,
          isStream: true,
          content: "",
          cacheReadTokens: 437_768,
          cacheCreationTokens: 0,
          totalInputTokens: 438_245,
          cacheHitRate: 437_768 / 438_245,
        },
      ],
      total: 2,
      page: 1,
      pageSize: 20,
      summary: {
        totalCny: 0.053,
        totalPromptTokens: 1144,
        totalCompletionTokens: 1514,
        totalRequests: 2,
        periodCny: 0.053,
        periodTokens: 967_786,
        isPeriodAggregate: true,
      },
    };
    mockState.usageSnapshot = {
      stats: {
        totalRequests: 2,
        totalTokens: 967_786,
        inputTokens: 1144,
        outputTokens: 1514,
        cacheReadTokens: 965_128,
        cacheCreationTokens: 0,
        totalCostCny: 0.053,
        actualCostCny: 0.053,
        avgDurationMs: 22_250,
      },
      trend: [],
      models: [
        {
          model: "deepseek-v4.1-flash",
          requests: 2,
          tokens: 967_786,
          inputTokens: 1144,
          outputTokens: 1514,
          cacheReadTokens: 965_128,
          cacheCreationTokens: 0,
          costCny: 0.053,
          actualCostCny: 0.053,
        },
      ],
      startDate: "2026-12-23",
      endDate: "2026-12-23",
      timezone: "Asia/Shanghai",
    };

    render(<UsageCenterView onOpenLogin={vi.fn()} onOpenRouting={vi.fn()} />);

    // Top KPI card shows ¥0.0000 wallet charge with 套餐免扣 and equivalent reference cost
    expect(screen.getByText("今日钱包实扣 (CNY)")).toBeInTheDocument();
    expect(screen.getByText("¥0.0000")).toBeInTheDocument();
    expect(
      screen.getByText("套餐抵扣折算 ¥0.0530（不扣钱包余额）"),
    ).toBeInTheDocument();

    // Data rows show 套餐免扣 ¥0.00 + 折算 ¥0.0264 instead of bare amber cash deduction
    const rows = screen.getAllByRole("row");
    const row1Cells = within(rows[1]).getAllByRole("cell");
    expect(row1Cells[2]).toHaveTextContent("套餐抵扣");
    expect(row1Cells[6]).toHaveTextContent("套餐免扣");
    expect(row1Cells[6]).toHaveTextContent("¥0.00");
    expect(row1Cells[6]).toHaveTextContent("折算 ¥0.0264");
    expect(row1Cells[6]).toHaveAttribute(
      "title",
      "套餐抵扣（不扣钱包余额） · 参考折算 ¥0.0264",
    );

    // Billing type quick filter switches query to balance / subscription
    const filterGroup = screen.getByRole("group", { name: "计费类型筛选" });
    fireEvent.click(
      within(filterGroup).getByRole("button", { name: "钱包余额" }),
    );
    expect(mockState.lastLogsQuery?.billingType).toBe("balance");
    fireEvent.click(
      within(filterGroup).getByRole("button", { name: "套餐抵扣" }),
    );
    expect(mockState.lastLogsQuery?.billingType).toBe("subscription");
  });
});
