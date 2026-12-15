import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AppId } from "./types";

export type ZhudongAuthMode = "web_session" | "access_token" | "api_key";

export interface ZhudongUserProfile {
  id: number;
  username: string;
  displayName: string;
  email: string;
  group: string;
  quota: number;
  usedQuota: number;
  quotaCny: number;
  usedQuotaCny: number;
  requestCount: number;
  affCode: string;
  status: number;
}

export interface ZhudongSessionSnapshot {
  authenticated: boolean;
  authMode: ZhudongAuthMode | null;
  baseUrl: string;
  quotaPerUnit: number;
  user: ZhudongUserProfile | null;
  quickApiKeyMasked: string | null;
  quickKeyGroup: string | null;
  quickKeyLabel: string | null;
  lastSyncedAt: number | null;
  autoSyncEnabled: boolean;
}

export interface ZhudongSiteStatus {
  systemName: string;
  version: string;
  emailVerification: boolean;
  turnstileCheck: boolean;
  quotaPerUnit: number;
  displayInCurrency: boolean;
  enableOnlineTopup: boolean;
  topUpLink: string;
  serverAddress: string;
  docsLink?: string;
  qqGroup?: string;
}

export interface ZhudongSiteProbeResult {
  reachable: boolean;
  latencyMs: number;
  status?: ZhudongSiteStatus;
  error?: string;
}

export interface ZhudongLoginWindowResult {
  opened: boolean;
  url: string;
}

export interface AccessTokenLoginInput {
  baseUrl?: string;
  accessToken: string;
  userId?: number;
}

export interface ApiKeyLoginInput {
  baseUrl?: string;
  apiKey: string;
  group?: string;
  label?: string;
}

export interface ZhudongToken {
  id: number;
  name: string;
  key: string;
  maskedKey: string;
  status: number;
  remainQuota: number;
  usedQuota: number;
  remainCny: number;
  usedCny: number;
  unlimitedQuota: boolean;
  group: string;
  expiredTime: number;
  createdTime: number;
  accessedTime: number;
  modelLimitsEnabled: boolean;
  modelLimits: string;
}

export interface ZhudongTokenListResponse {
  items: ZhudongToken[];
  total: number;
  page: number;
  size: number;
}

export interface ZhudongCreateTokenInput {
  name: string;
  group: string;
  remainQuota?: number;
  unlimitedQuota: boolean;
  expiredTime?: number;
  modelLimitsEnabled?: boolean;
  modelLimits?: string;
}

export interface ZhudongLogsQuery {
  page?: number;
  pageSize?: number;
  modelName?: string;
  tokenName?: string;
  startTimestamp?: number;
  endTimestamp?: number;
}

export interface ZhudongLogsSummary {
  totalCny: number;
  totalPromptTokens: number;
  totalCompletionTokens: number;
  totalRequests: number;
  periodCny?: number | null;
  periodTokens?: number | null;
  isPeriodAggregate?: boolean;
}

export interface ZhudongLogItem {
  id: number;
  createdAt: number;
  logType: number;
  modelName: string;
  tokenName: string;
  group: string;
  promptTokens: number;
  completionTokens: number;
  quota: number;
  costCny: number;
  useTime: number;
  isStream: boolean;
  content: string;
  cacheReadTokens?: number;
  cacheCreationTokens?: number;
  totalInputTokens?: number;
  cacheHitRate?: number | null;
}

export interface ZhudongLogsPage {
  items: ZhudongLogItem[];
  total: number;
  page: number;
  pageSize: number;
  summary: ZhudongLogsSummary;
}

export interface ZhudongGroupInfo {
  name: string;
  ratio: number;
  ratioLabel: string;
  description: string;
  highlight: boolean;
  usable: boolean;
}

export interface ZhudongModelInfo {
  id: string;
  vendor: string;
  protocol: string;
  groups: string[];
  billingType: "token" | "per_call" | "group" | string;
  inputPriceCny: number;
  outputPriceCny: number;
  modelRatio: number;
  completionRatio: number;
  tag: string;
  description?: string;
  cacheReadPriceCny?: number | null;
}

export interface ZhudongPricingSnapshot {
  source: string;
  groups: ZhudongGroupInfo[];
  models: ZhudongModelInfo[];
}

export interface ZhudongTopupResult {
  success: boolean;
  quotaAdded: number;
  amountCny: number;
  message: string;
}

export interface ZhudongKeyBilling {
  valid: boolean;
  hardLimitUsd: number;
  usedUsd: number;
  remainingUsd: number;
  models: string[];
  latencyMs: number;
  message: string;
  networkError?: boolean;
  billingAvailable?: boolean;
}

export interface ZhudongBridgedProvider {
  id: string;
  name: string;
  group: string;
  isActive: boolean;
  inLiveConfig: boolean;
  apiFormat: string | null;
  endpoint?: string | null;
  usesLegacyDomain?: boolean;
  model?: string | null;
}

export interface ZhudongAppSyncStatus {
  app: AppId;
  additive: boolean;
  supportsLocalProxy: boolean;
  hasZhudongProvider: boolean;
  isActive: boolean;
  activeProviderId: string | null;
  activeProviderName: string | null;
  isOfficialActive: boolean;
  hasLegacyDomain?: boolean;
  zhudongProviders: ZhudongBridgedProvider[];
}

export interface ZhudongLegacyMigrationReport {
  migratedCount: number;
  failedCount: number;
  migratedApps: string[];
  errors: string[];
}

export interface ZhudongInjectRequest {
  app: AppId;
  tokenId?: number | null;
  apiKey: string;
  tokenName: string;
  group: string;
  model?: string | null;
  haikuModel?: string | null;
  sonnetModel?: string | null;
  opusModel?: string | null;
  apiFormat?: string | null;
  activate: boolean;
  enableProxyRoute?: boolean | null;
  extraModels?: string[] | null;
}

export interface ZhudongInjectResult {
  app: string;
  providerId: string;
  providerName: string;
  activated: boolean;
  proxyRouted: boolean;
  configSummary: string;
}

export type ZhudongDesktopInstallerAppId =
  | "workbuddy"
  | "dsh"
  | "dsh-desktop"
  | "codex"
  | "kimi"
  | "opencode"
  | "claude-desktop";

export type ZhudongLaunchAppId = AppId | ZhudongDesktopInstallerAppId;

export interface ZhudongDesktopClientsStatus {
  workbuddy: boolean;
  dsh: boolean;
  dshDesktop: boolean;
  codex: boolean;
  kimi: boolean;
  opencode: boolean;
  claudeDesktop: boolean;
}

export interface ZhudongAppLaunchResult {
  app: string;
  mode: "desktop" | "terminal" | string;
  restarted: boolean;
  targetPath: string | null;
  message: string;
}

export interface ZhudongInstallerResult {
  app: string;
  version: string | null;
  installerPath: string;
  launched: boolean;
  message: string;
}

export interface ZhudongInstallerProgressPayload {
  app: string;
  stage:
    | "resolving"
    | "downloading"
    | "verifying"
    | "launching"
    | "done"
    | "error"
    | string;
  line: string;
  percent?: number;
}

export const DEFAULT_QUOTA_PER_UNIT = 500_000;

export function quotaToCurrency(
  quota: number | null | undefined,
  quotaPerUnit: number | null | undefined = DEFAULT_QUOTA_PER_UNIT,
): number {
  if (typeof quota !== "number" || !Number.isFinite(quota)) return 0;
  const unit =
    typeof quotaPerUnit === "number" && quotaPerUnit > 0
      ? quotaPerUnit
      : DEFAULT_QUOTA_PER_UNIT;
  return quota / unit;
}

export function formatCny(
  amount: number | null | undefined,
  digits = 2,
): string {
  if (typeof amount !== "number" || !Number.isFinite(amount)) {
    return `¥${(0).toFixed(digits)}`;
  }
  return `¥${amount.toFixed(digits)}`;
}

export function getSessionBalanceCny(
  session: ZhudongSessionSnapshot | null | undefined,
): number | null {
  if (!session || !session.authenticated || !session.user) return null;
  if (
    typeof session.user.quotaCny === "number" &&
    Number.isFinite(session.user.quotaCny)
  ) {
    return session.user.quotaCny;
  }
  return quotaToCurrency(session.user.quota, session.quotaPerUnit);
}

export const zhudongApi = {
  async getSession(): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>("zhudong_get_session");
  },

  async getSiteStatus(baseUrl?: string): Promise<ZhudongSiteStatus> {
    return await invoke<ZhudongSiteStatus>("zhudong_get_site_status", {
      ...(baseUrl ? { baseUrl } : {}),
    });
  },

  async openLoginWindow(path?: string): Promise<ZhudongLoginWindowResult> {
    return await invoke<ZhudongLoginWindowResult>("zhudong_open_login_window", {
      ...(path ? { path } : {}),
    });
  },

  async loginWithAccessToken(
    input: AccessTokenLoginInput,
  ): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>(
      "zhudong_login_with_access_token",
      { input },
    );
  },

  async loginWithApiKey(
    input: ApiKeyLoginInput,
  ): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>("zhudong_login_with_api_key", {
      input,
    });
  },

  async refreshProfile(): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>("zhudong_refresh_profile");
  },

  async logout(): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>("zhudong_logout");
  },

  async listTokens(
    page?: number,
    size?: number,
  ): Promise<ZhudongTokenListResponse> {
    return await invoke<ZhudongTokenListResponse>("zhudong_list_tokens", {
      ...(page !== undefined ? { page } : {}),
      ...(size !== undefined ? { size } : {}),
    });
  },

  async createToken(input: ZhudongCreateTokenInput): Promise<ZhudongToken> {
    return await invoke<ZhudongToken>("zhudong_create_token", { input });
  },

  async deleteToken(id: number): Promise<boolean> {
    return await invoke<boolean>("zhudong_delete_token", { id });
  },

  async clearTokenModelLimits(id: number): Promise<boolean> {
    return await invoke<boolean>("zhudong_clear_token_model_limits", { id });
  },

  async revealTokenKey(id: number): Promise<string> {
    return await invoke<string>("zhudong_reveal_token_key", { id });
  },

  async fetchLogs(input?: ZhudongLogsQuery): Promise<ZhudongLogsPage> {
    return await invoke<ZhudongLogsPage>("zhudong_fetch_logs", {
      ...(input ? { input } : {}),
    });
  },

  async fetchPricing(): Promise<ZhudongPricingSnapshot> {
    return await invoke<ZhudongPricingSnapshot>("zhudong_fetch_pricing");
  },

  async redeemCode(key: string): Promise<ZhudongTopupResult> {
    return await invoke<ZhudongTopupResult>("zhudong_redeem_code", { key });
  },

  async probeApiKey(apiKey?: string): Promise<ZhudongKeyBilling> {
    return await invoke<ZhudongKeyBilling>("zhudong_probe_api_key", {
      ...(apiKey ? { apiKey } : {}),
    });
  },

  async getAppsSyncStatus(apps?: AppId[]): Promise<ZhudongAppSyncStatus[]> {
    return await invoke<ZhudongAppSyncStatus[]>(
      "zhudong_get_apps_sync_status",
      {
        ...(apps ? { apps } : {}),
      },
    );
  },

  async injectProvider(
    request: ZhudongInjectRequest,
  ): Promise<ZhudongInjectResult> {
    return await invoke<ZhudongInjectResult>("zhudong_inject_provider", {
      request,
    });
  },

  async batchInjectProviders(
    requests: ZhudongInjectRequest[],
  ): Promise<ZhudongInjectResult[]> {
    return await invoke<ZhudongInjectResult[]>(
      "zhudong_batch_inject_providers",
      { requests },
    );
  },

  async migrateLegacyProviders(): Promise<ZhudongLegacyMigrationReport> {
    return await invoke<ZhudongLegacyMigrationReport>(
      "zhudong_migrate_legacy_providers",
    );
  },

  async switchOfficial(app: AppId): Promise<ZhudongInjectResult> {
    return await invoke<ZhudongInjectResult>("zhudong_switch_official", {
      app,
    });
  },

  async deactivateProvider(
    app: AppId,
    providerId?: string,
  ): Promise<ZhudongInjectResult> {
    return await invoke<ZhudongInjectResult>("zhudong_deactivate_provider", {
      app,
      ...(providerId ? { providerId } : {}),
    });
  },

  async restartAndOpenApp(
    app: ZhudongLaunchAppId,
  ): Promise<ZhudongAppLaunchResult> {
    return await invoke<ZhudongAppLaunchResult>(
      "zhudong_restart_and_open_app",
      { app },
    );
  },

  async downloadAndLaunchInstaller(
    app: ZhudongDesktopInstallerAppId,
  ): Promise<ZhudongInstallerResult> {
    return await invoke<ZhudongInstallerResult>(
      "zhudong_download_and_launch_installer",
      { app },
    );
  },

  async detectDesktopClients(): Promise<ZhudongDesktopClientsStatus> {
    return await invoke<ZhudongDesktopClientsStatus>(
      "zhudong_detect_desktop_clients",
    );
  },

  async onAuthChanged(
    handler: (payload: unknown) => void,
  ): Promise<UnlistenFn> {
    return await listen("zhudong-auth-changed", (event) => {
      handler(event.payload);
    });
  },

  async onWebLoginCompleted(
    handler: (payload: unknown) => void,
  ): Promise<UnlistenFn> {
    return await listen("zhudong-web-login-completed", (event) => {
      handler(event.payload);
    });
  },

  async onSynced(handler: (payload: unknown) => void): Promise<UnlistenFn> {
    return await listen("zhudong-synced", (event) => {
      handler(event.payload);
    });
  },

  async onInstallerProgress(
    handler: (payload: ZhudongInstallerProgressPayload) => void,
  ): Promise<UnlistenFn> {
    return await listen<ZhudongInstallerProgressPayload>(
      "zhudong-installer-progress",
      (event) => {
        handler(event.payload);
      },
    );
  },
};
