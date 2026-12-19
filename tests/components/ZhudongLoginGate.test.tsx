import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ZhudongLoginGate } from "@/components/zhudong/ZhudongLoginGate";

const mocks = vi.hoisted(() => ({
  openExternal: vi.fn().mockResolvedValue(undefined),
  passwordLogin: vi.fn(),
  twoFactorLogin: vi.fn(),
  personalKeyLogin: vi.fn(),
  apiKeyLogin: vi.fn(),
  toastSuccess: vi.fn(),
  toastError: vi.fn(),
  toastInfo: vi.fn(),
}));

vi.mock("@/lib/api/settings", () => ({
  settingsApi: {
    openExternal: mocks.openExternal,
  },
}));

vi.mock("@/lib/toast", () => ({
  toast: {
    success: mocks.toastSuccess,
    error: mocks.toastError,
    info: mocks.toastInfo,
  },
}));

vi.mock("@/hooks/useZhudong", () => ({
  useZhudongSiteStatus: () => ({
    data: {
      reachable: true,
      latencyMs: 28,
      status: {
        systemName: "诛冬API",
        version: "2.4.63-zhudong",
        publicSettings: {
          registrationEnabled: true,
          passwordResetEnabled: true,
          passkeyEnabled: true,
          totpEnabled: true,
        },
      },
    },
    isLoading: false,
    isFetching: false,
    refetch: vi.fn(),
  }),
  useZhudongPricing: () => ({
    data: {
      source: "live",
      groups: [
        {
          name: "deepseek",
          ratio: 0.12,
          ratioLabel: "0.12x",
          description: "",
          highlight: true,
          usable: true,
        },
      ],
      models: [],
    },
  }),
  useZhudongLoginWithPassword: () => ({
    isPending: false,
    mutateAsync: mocks.passwordLogin,
  }),
  useZhudongLoginWith2fa: () => ({
    isPending: false,
    mutateAsync: mocks.twoFactorLogin,
  }),
  useZhudongLoginWithPersonalApiKey: () => ({
    isPending: false,
    mutateAsync: mocks.personalKeyLogin,
  }),
  useZhudongLoginWithApiKey: () => ({
    isPending: false,
    mutateAsync: mocks.apiKeyLogin,
  }),
}));

describe("ZhudongLoginGate (Sub2API 3-mode auth)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("opens native register and forgot-password URLs in external browser without rewriting CAPTCHA", async () => {
    render(<ZhudongLoginGate open onOpenChange={vi.fn()} />);

    expect(screen.getByText("账密登录")).toBeInTheDocument();
    expect(screen.getByText("个人接口密钥")).toBeInTheDocument();
    expect(screen.getByText("API Key 极速")).toBeInTheDocument();
    expect(screen.queryByText(/sign-in/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /前往官网注册/ }));
    await waitFor(() => {
      expect(mocks.openExternal).toHaveBeenCalledWith(
        "https://zdai.xyz/register",
      );
    });

    fireEvent.click(screen.getByRole("button", { name: /忘记密码/ }));
    await waitFor(() => {
      expect(mocks.openExternal).toHaveBeenCalledWith(
        "https://zdai.xyz/forgot-password",
      );
    });
  });

  it("transitions seamlessly from password login into 6-digit TOTP 2FA verification", async () => {
    mocks.passwordLogin.mockResolvedValueOnce({
      requires2fa: true,
      session: null,
      tempToken: "tmp_tok_123",
      userEmailMasked: "a***@example.com",
      requiredFactors: ["totp"],
      passedFactors: ["password"],
      nextFactor: "totp",
    });
    mocks.twoFactorLogin.mockResolvedValueOnce({
      authenticated: true,
      authMode: "password_jwt",
    });

    const onAuthenticated = vi.fn();
    const onOpenChange = vi.fn();
    render(
      <ZhudongLoginGate
        open
        onOpenChange={onOpenChange}
        onAuthenticated={onAuthenticated}
      />,
    );

    fireEvent.change(screen.getByPlaceholderText("输入注册邮箱或用户名"), {
      target: { value: "alice@example.com" },
    });
    fireEvent.change(screen.getByPlaceholderText("输入账号密码"), {
      target: { value: "secret-pass" },
    });
    fireEvent.click(screen.getByRole("button", { name: /安全登录诛冬账户/ }));

    await waitFor(() => {
      expect(screen.getByText("两步验证（2FA TOTP）")).toBeInTheDocument();
    });
    expect(screen.getByText("a***@example.com")).toBeInTheDocument();

    const totpInput = screen.getByPlaceholderText("请输入 6 位数字验证码");
    fireEvent.change(totpInput, { target: { value: "123456" } });
    // Bypass 1.2s anti-spam debounce using fake/future timestamp not needed if we wait or mock Date.now
    const dateNowSpy = vi.spyOn(Date, "now").mockReturnValue(Date.now() + 2000);
    fireEvent.click(screen.getByRole("button", { name: /验证并完成登录/ }));

    await waitFor(() => {
      expect(mocks.twoFactorLogin).toHaveBeenCalledWith({
        baseUrl: "https://zdai.xyz",
        tempToken: "tmp_tok_123",
        totpCode: "123456",
        identifier: "alice@example.com",
        password: "secret-pass",
      });
    });
    expect(onAuthenticated).toHaveBeenCalled();
    expect(onOpenChange).toHaveBeenCalledWith(false);
    dateNowSpy.mockRestore();
  });

  it("activates rate-limit cooldown banner on [RATE_LIMITED] without auto-retrying", async () => {
    mocks.passwordLogin.mockRejectedValueOnce(
      new Error("[RATE_LIMITED] 登录请求过多 (Retry-After: 30s)"),
    );

    render(<ZhudongLoginGate open onOpenChange={vi.fn()} />);

    fireEvent.change(screen.getByPlaceholderText("输入注册邮箱或用户名"), {
      target: { value: "alice@example.com" },
    });
    fireEvent.change(screen.getByPlaceholderText("输入账号密码"), {
      target: { value: "secret-pass" },
    });
    fireEvent.click(screen.getByRole("button", { name: /安全登录诛冬账户/ }));

    await waitFor(() => {
      expect(screen.getByText(/限流冷却中（30s）/)).toBeInTheDocument();
    });
    expect(mocks.passwordLogin).toHaveBeenCalledTimes(1);
  });

  it("supports uak_ personal API key login without User ID and links to /profile", async () => {
    mocks.personalKeyLogin.mockResolvedValueOnce({
      authenticated: true,
      authMode: "personal_api_key",
      allowApiKeyWrite: true,
    });

    const onAuthenticated = vi.fn();
    render(
      <ZhudongLoginGate
        open
        onOpenChange={vi.fn()}
        onAuthenticated={onAuthenticated}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "个人接口密钥" }));
    expect(screen.queryByText(/New-Api-User/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /去官网生成 uak_/ }));
    await waitFor(() => {
      expect(mocks.openExternal).toHaveBeenCalledWith(
        "https://zdai.xyz/profile",
      );
    });

    fireEvent.change(screen.getByPlaceholderText("uak_..."), {
      target: { value: "uak_test_token_value" },
    });
    fireEvent.click(screen.getByRole("button", { name: /验证并保存个人密钥/ }));

    await waitFor(() => {
      expect(mocks.personalKeyLogin).toHaveBeenCalledWith({
        baseUrl: "https://zdai.xyz",
        personalApiKey: "uak_test_token_value",
      });
    });
    expect(onAuthenticated).toHaveBeenCalled();
  });

  it("clears transient 2FA state and credentials when switching away from password tab", async () => {
    mocks.passwordLogin.mockResolvedValueOnce({
      requires2fa: true,
      session: null,
      tempToken: "tmp_tok_sensitive",
      userEmailMasked: "a***@example.com",
      requiredFactors: ["totp"],
      passedFactors: ["password"],
      nextFactor: "totp",
    });

    render(<ZhudongLoginGate open onOpenChange={vi.fn()} />);

    fireEvent.change(screen.getByPlaceholderText("输入注册邮箱或用户名"), {
      target: { value: "alice@example.com" },
    });
    fireEvent.change(screen.getByPlaceholderText("输入账号密码"), {
      target: { value: "secret-pass" },
    });
    fireEvent.click(screen.getByRole("button", { name: /安全登录诛冬账户/ }));

    await waitFor(() => {
      expect(screen.getByText("两步验证（2FA TOTP）")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: "个人接口密钥" }));
    fireEvent.click(screen.getByRole("button", { name: /账密登录/ }));

    expect(screen.queryByText("两步验证（2FA TOTP）")).not.toBeInTheDocument();
    expect(screen.getByPlaceholderText("输入账号密码")).toBeInTheDocument();
  });
});
