import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { extractErrorMessage } from "@/utils/errorUtils";
import type { AppId } from "./types";

export type ZhudongAuthMode =
  | "password_jwt"
  | "personal_api_key"
  | "api_key"
  | "legacy_pat";

export interface ZhudongUserProfile {
  id: number;
  username: string;
  displayName: string;
  email: string;
  role: string;
  group: string;
  allowedGroups: number[];
  /** Native 1:1 CNY balance */
  balance: number;
  /** Native 1:1 CNY total recharged */
  totalRecharged: number;
  /** Pay-as-you-go base concurrency (default 100) */
  concurrency: number;
  quota: number;
  usedQuota: number;
  /** Native 1:1 CNY balance (equals balance) */
  quotaCny: number;
  usedQuotaCny: number;
  requestCount: number;
  affCode: string;
  status: number;
  statusText: string;
  createdAt?: string | null;
  updatedAt?: string | null;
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
  allowApiKeyWrite: boolean;
  legacyPatDeprecated: boolean;
  personalApiKeyPrefix: string | null;
}

export interface Sub2PublicSettings {
  siteName: string;
  siteSubtitle: string;
  apiBaseUrl: string;
  docUrl: string;
  version: string;
  codexClientVersion: string;
  serverTimezone: string;
  serverUtcOffset: string;
  registrationEnabled: boolean;
  emailVerifyEnabled: boolean;
  passwordResetEnabled: boolean;
  totpEnabled: boolean;
  passkeyEnabled: boolean;
  paymentEnabled: boolean;
  purchaseSubscriptionEnabled: boolean;
  purchaseSubscriptionUrl: string;
  modelPlazaEnabled: boolean;
  modelPlazaRequireAuth: boolean;
  channelMonitorEnabled: boolean;
  channelMonitorHideThroughput: boolean;
  affiliateEnabled: boolean;
  personalApiKeyEnabled: boolean;
  apiKeyCreateVerificationEnabled: boolean;
  turnstileEnabled: boolean;
  promoCodeEnabled: boolean;
  teamsEnabled: boolean;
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
  publicSettings?: Sub2PublicSettings | null;
}

export interface ZhudongSiteProbeResult {
  reachable: boolean;
  latencyMs: number;
  status?: ZhudongSiteStatus;
  error?: string;
}

export interface PasswordLoginInput {
  baseUrl?: string;
  identifier: string;
  password: string;
}

export interface PasswordLoginResult {
  requires2fa: boolean;
  session: ZhudongSessionSnapshot | null;
  tempToken: string | null;
  userEmailMasked: string | null;
  requiredFactors: string[];
  passedFactors: string[];
  nextFactor: string | null;
}

export interface TwoFactorLoginInput {
  baseUrl?: string;
  tempToken: string;
  totpCode: string;
  identifier: string;
  password: string;
}

export interface PersonalApiKeyLoginInput {
  baseUrl?: string;
  personalApiKey: string;
}

export interface ApiKeyLoginInput {
  baseUrl?: string;
  apiKey: string;
  group?: string;
  label?: string;
}

export interface Sub2PeakValleyState {
  timezone: string;
  now: string;
  isWorkday: boolean;
  isPeak: boolean;
  isValley: boolean;
  period: string;
  currentRatio: number;
  ratio: number;
  multiplier: number;
  peakRatio: number;
  valleyRatio: number;
  label: string;
  nextTransitionHint: string;
  nextChange: string;
  nextTransitionAt: string | null;
}

export interface Sub2GroupMetaItem {
  groupId: number;
  name: string;
  groupName: string;
  description: string;
  platform: string;
  rateMultiplier: number;
  effectiveMultiplier: number | null;
  subscriptionType: string;
  isSubscription?: boolean;
  billingType: string;
  billingLabel: string;
  ratioLabel: string;
  isValley: boolean | null;
  isPeak: boolean | null;
  tags: string[];
  cacheApplicable: boolean;
  onlineAccounts: number;
  totalAccounts: number;
  onlineChannels: number;
  totalChannels: number;
  configuredModels: string[];
  vendorCluster: string;
  vendor: string;
  sortOrder: number;
}

export interface Sub2StatusMeta {
  peakValleyState: Sub2PeakValleyState | null;
  groupsMeta: Sub2GroupMetaItem[];
  updatedAt: string | null;
}

export interface Sub2MonitorLatency {
  sampleCount: number;
  p50Ms: number;
  p90Ms: number;
  p95Ms: number;
  avgMs: number;
}

export interface Sub2MonitorMetrics {
  successRequests: number;
  errorRequests: number;
  requestCount: number;
  hasTraffic: boolean;
  inputTokens: number;
  outputTokens: number;
  cacheCreationTokens: number;
  cacheReadTokens: number;
  tokenCount: number;
  rpm: number;
  tpm: number;
  errorRate: number;
  successRate: number;
  cacheRate: number;
  ttft: Sub2MonitorLatency | null;
  duration: Sub2MonitorLatency | null;
}

export interface Sub2MonitorHealth {
  overall: string;
  errorRate: string;
  ttft: string;
  cache: string;
  score: number;
  errorRateScore: number;
  ttftScore: number;
  cacheScore: number;
  minimumSample: number;
}

export interface Sub2MonitorTrendPoint {
  bucketStart: string;
  metrics: Sub2MonitorMetrics | null;
  health: Sub2MonitorHealth | null;
}

export interface Sub2ChannelMonitorSnapshot {
  enabled: boolean;
  refreshIntervalSeconds: number;
  computedAt: string | null;
  dataThrough: string | null;
  aggregationLagSeconds: number | null;
  metrics: Sub2MonitorMetrics | null;
  health: Sub2MonitorHealth | null;
  trend: Sub2MonitorTrendPoint[];
  platforms: string[];
}

export interface Sub2AvailableGroup {
  id: number;
  name: string;
  description: string;
  platform: string;
  rateMultiplier: number;
  userRateMultiplier: number | null;
  subscriptionType: string;
  dailyLimitCny: number | null;
  weeklyLimitCny: number | null;
  monthlyLimitCny: number | null;
  isExclusive: boolean;
  status: string;
}

export interface Sub2ModelPricing {
  inputPrice: number;
  outputPrice: number;
  cacheReadPrice: number | null;
  cacheCreationPrice: number | null;
}

export interface Sub2ModelPlazaModel {
  name: string;
  platform: string;
  pricing: Sub2ModelPricing | null;
  officialPricing: Sub2ModelPricing | null;
  longContextBasis: string | null;
  timePricing: unknown;
  contextWindow: number | null;
  maxOutputTokens: number | null;
  inputModalities: string[];
  outputModalities: string[];
  reasoning: boolean;
  toolCall: boolean;
  family: string;
  billingType: string;
}

export interface Sub2ModelPlazaGroup {
  id: number;
  name: string;
  description: string;
  platform: string;
  subscriptionType: string;
  rateMultiplier: number;
  userRateMultiplier: number | null;
  peakRateEnabled: boolean;
  peakStart: string | null;
  peakEnd: string | null;
  peakRateMultiplier: number | null;
  isExclusive: boolean;
  models: Sub2ModelPlazaModel[];
}

export interface Sub2ModelPlazaResponse {
  description: string;
  groups: Sub2ModelPlazaGroup[];
}

export type ZhudongModelCategory =
  | "chat"
  | "image"
  | "tool"
  | "audio"
  | "video"
  | "embedding"
  | "rerank";

export interface ZhudongGroupInfo {
  id?: number | null;
  name: string;
  ratio: number;
  ratioLabel: string;
  description: string;
  highlight: boolean;
  usable: boolean;
  userRateMultiplier?: number | null;
  effectiveMultiplier?: number | null;
  billingType?: string;
  billingLabel?: string;
  subscriptionType?: string;
  isSubscription?: boolean;
  platform?: string;
  isExclusive?: boolean;
  isValley?: boolean | null;
  isPeak?: boolean | null;
  peakRateEnabled?: boolean;
  peakStart?: string | null;
  peakEnd?: string | null;
  peakRateMultiplier?: number | null;
  valleyRateMultiplier?: number | null;
  onlineChannels?: number | null;
  totalChannels?: number | null;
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
  longContextBasis?: string | null;
  contextWindow?: number | null;
  maxOutputTokens?: number | null;
  inputModalities?: string[];
  outputModalities?: string[];
  modelCategory?: ZhudongModelCategory | string | null;
  isChatModel?: boolean;
  reasoning?: boolean;
  toolCall?: boolean;
  family?: string;
}

export interface ZhudongPricingSnapshot {
  source: string;
  groups: ZhudongGroupInfo[];
  models: ZhudongModelInfo[];
  peakValleyState?: Sub2PeakValleyState | null;
}

export interface ZhudongToken {
  id: number;
  name: string;
  key: string;
  keyPrefix: string;
  maskedKey: string;
  hasPlaintext: boolean;
  status: number;
  statusText: string;
  remainQuota: number;
  usedQuota: number;
  /** Native 1:1 CNY quota ceiling (0 = unlimited) */
  quotaCny: number;
  /** Native 1:1 CNY remaining */
  remainCny: number;
  /** Native 1:1 CNY used */
  usedCny: number;
  unlimitedQuota: boolean;
  groupId: number | null;
  groupIds: number[];
  group: string;
  expiredTime: number;
  expiresAt: string | null;
  createdTime: number;
  accessedTime: number;
  modelLimitsEnabled: boolean;
  modelLimits: string;
  modelLimitsList: string[];
  concurrencyLimit: number | null;
  rateLimit5h: number | null;
  rateLimit1d: number | null;
  rateLimit7d: number | null;
  needsRotation: boolean;
  hasSealedSecret: boolean;
}

export interface ZhudongTokenListQuery {
  page?: number;
  size?: number;
  search?: string;
  status?: string;
  groupId?: number;
}

export interface ZhudongTokenListResponse {
  items: ZhudongToken[];
  total: number;
  page: number;
  size: number;
}

export interface Sub2KeyVerificationInput {
  method: "password" | "totp" | string;
  password?: string;
  totpCode?: string;
}

export interface Sub2VerificationFactors {
  required: boolean;
  bypassedByApiKey: boolean;
  passwordEnabled: boolean;
  totpEnabled: boolean;
  passkeyEnabled: boolean;
  methods: string[];
}

export interface ZhudongCreateTokenInput {
  name: string;
  group: string;
  groupId?: number | null;
  groupIds?: number[] | null;
  /** Native 1:1 CNY quota ceiling (0 or omitted when unlimitedQuota=true) */
  quotaCny?: number | null;
  remainQuota?: number | null;
  unlimitedQuota: boolean;
  expiresInDays?: number | null;
  expiredTime?: number | null;
  concurrencyLimit?: number | null;
  rateLimit5h?: number | null;
  rateLimit1d?: number | null;
  rateLimit7d?: number | null;
  modelLimitsEnabled?: boolean;
  modelLimits?: string;
  modelLimitsList?: string[];
  verification?: Sub2KeyVerificationInput | null;
}

export interface ZhudongUpdateTokenInput {
  id: number;
  name?: string;
  groupId?: number | null;
  groupIds?: number[] | null;
  status?: string;
  /** Native 1:1 CNY quota ceiling (0 = unlimited) */
  quotaCny?: number | null;
  expiresInDays?: number | null;
  concurrencyLimit?: number | null;
  rateLimit5h?: number | null;
  rateLimit1d?: number | null;
  rateLimit7d?: number | null;
  regenerateKey?: boolean;
  verification?: Sub2KeyVerificationInput | null;
}

export interface ZhudongLocalSecretResult {
  id: number;
  maskedKey: string;
  hasPlaintext: boolean;
}

export interface Sub2KeyModelLimits {
  modelLimitsEnabled: boolean;
  modelLimits: string[];
}

export interface Sub2BoostItem {
  id: number;
  userId: number;
  amount: number;
  startsAt: string | null;
  expiresAt: string | null;
  status: string;
  sourceRef: string;
  createdAt: string | null;
}

export interface Sub2BoostSummary {
  baseConcurrency: number;
  subscriptionConcurrency: number | null;
  boostDelta: number;
  effectiveConcurrency: number;
  effectiveSubscriptionConcurrency: number | null;
  boosts: Sub2BoostItem[];
}

export interface Sub2PlanItem {
  id: number;
  name: string;
  description: string;
  price: number;
  originalPrice: number | null;
  groupId: number | null;
  groupName: string;
  validityDays: number;
  validityHours: number | null;
  isBoost: boolean;
  boostAmount: number | null;
  dailyLimitCny: number | null;
  weeklyLimitCny: number | null;
  monthlyLimitCny: number | null;
  concurrency: number | null;
  balancePayEnabled: boolean;
  status: string;
  tags: string[];
}

export interface Sub2SubscriptionWindowProgress {
  usedCny: number;
  limitCny: number | null;
  remainingCny: number | null;
  percent: number;
  resetsAt: string | null;
}

export interface Sub2SubscriptionItem {
  id: number;
  groupId: number;
  groupName: string;
  planName: string;
  status: string;
  startsAt: string | null;
  expiresAt: string | null;
  daysRemaining: number | null;
  concurrency: number | null;
  daily: Sub2SubscriptionWindowProgress | null;
  weekly: Sub2SubscriptionWindowProgress | null;
  monthly: Sub2SubscriptionWindowProgress | null;
}

export interface Sub2SubscriptionOverview {
  activeCount: number;
  items: Sub2SubscriptionItem[];
}

export interface Sub2BalancePurchaseResult {
  orderId: number;
  outTradeNo: string;
  planId: number;
  groupId: number | null;
  planName: string;
  price: number;
  newBalance: number;
  isBoost: boolean;
  expiresAt: string | null;
}

export interface Sub2PaymentMethod {
  type: string;
  name: string;
  enabled: boolean;
  feeRate: number;
  minAmount: number | null;
  maxAmount: number | null;
}

export interface Sub2PaymentConfig {
  enabled: boolean;
  currency: string;
  minAmount: number;
  maxAmount: number;
  presetAmounts: number[];
  methods: Sub2PaymentMethod[];
  balancePayEnabled: boolean;
}

export interface Sub2CreatePaymentOrderInput {
  orderType: "balance" | "subscription";
  amount?: number;
  planId?: number;
  paymentType: string;
  isMobile?: boolean;
}

export interface Sub2PaymentOrderResult {
  orderId: number;
  amount: number;
  payAmount: number;
  feeRate: number;
  status: string;
  resultType: string;
  paymentType: string;
  outTradeNo: string;
  payUrl: string | null;
  qrCode: string | null;
  currency: string;
  expiresAt: string | null;
}

export interface ZhudongTopupResult {
  success: boolean;
  quotaAdded: number;
  amountCny: number;
  newBalance: number | null;
  redeemType: string;
  message: string;
}

export interface Sub2RedeemHistoryItem {
  id: number;
  code: string;
  redeemType: string;
  value: number;
  usedAt: string | null;
  notes: string;
}

export interface Sub2RedeemHistoryPage {
  items: Sub2RedeemHistoryItem[];
  total: number;
  page: number;
  pageSize: number;
}

export interface Sub2UsageSnapshotQuery {
  startDate?: string;
  endDate?: string;
  timezone?: string;
}

export interface Sub2UsageStats {
  totalRequests: number;
  totalTokens: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
  totalCostCny: number;
  actualCostCny: number;
  avgDurationMs: number;
}

export interface Sub2UsageTrendPoint {
  date: string;
  requests: number;
  tokens: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
  costCny: number;
  actualCostCny: number;
}

export interface Sub2UsageModelStat {
  model: string;
  requests: number;
  tokens: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
  costCny: number;
  actualCostCny: number;
}

export interface Sub2UsageSnapshot {
  stats: Sub2UsageStats;
  trend: Sub2UsageTrendPoint[];
  models: Sub2UsageModelStat[];
  startDate: string;
  endDate: string;
  timezone: string;
}

export interface ZhudongLogsQuery {
  page?: number;
  pageSize?: number;
  modelName?: string;
  tokenName?: string;
  apiKeyId?: number;
  groupId?: number;
  startTimestamp?: number;
  endTimestamp?: number;
  startDate?: string;
  endDate?: string;
  timezone?: string;
  billingType?: "balance" | "subscription" | "";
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
  /** Actual wallet cash deducted (0 for subscription-billed calls; equivalent reference value is in actualCostCny) */
  costCny: number;
  actualCostCny?: number;
  totalCostCny?: number;
  useTime: number;
  durationMs?: number;
  firstTokenMs?: number | null;
  billingType?: string;
  billingMode?: string;
  subscriptionId?: number | null;
  apiKeyId?: number | null;
  groupId?: number | null;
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

export interface Sub2AccountGroupInfo {
  id: number;
  name: string;
  platform: string;
  rateMultiplier: number;
  subscriptionType: string;
  description: string;
}

export interface Sub2AccountKeyInfo {
  id: number;
  name: string;
  keyPrefix: string;
  status: string;
  isUsable: boolean;
  unusableCause: string | null;
  expiresAt: string | null;
  daysUntilExpiry: number | null;
  quotaLimited: boolean;
  quotaLimitCny: number;
  quotaUsedCny: number;
  quotaRemainingCny: number;
  concurrencyLimit: number | null;
  routeMode: string | null;
  groups: Sub2AccountGroupInfo[];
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
  httpStatus?: number | null;
  errorKind?: string | null;
  errorReason?: string | null;
  retryAfterSeconds?: number | null;
  accountKey?: Sub2AccountKeyInfo | null;
  accountBalanceCny?: number | null;
  unlimitedQuota?: boolean;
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
  keyPrefix?: string | null;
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

export interface ZhudongParsedError {
  code: string | null;
  message: string;
  retryAfterSeconds: number | null;
  raw: string;
}

/**
 * Format a native 1:1 CNY amount directly as `¥xx.xx`.
 * Sub2API `/api/v1/*` and `/v1/account/*` return yuan 1:1 — NEVER scale by 500,000.
 */
export function formatCny(
  amount: number | null | undefined,
  digits = 2,
): string {
  if (typeof amount !== "number" || !Number.isFinite(amount)) {
    return `¥${(0).toFixed(digits)}`;
  }
  return `¥${amount.toFixed(digits)}`;
}

/**
 * Format a native 1:1 CNY amount while preserving up to `maxDigits` precision
 * and trimming trailing zeros down to at least `minDigits`.
 */
export function formatCnyPrecise(
  amount: number | null | undefined,
  minDigits = 2,
  maxDigits = 5,
): string {
  if (typeof amount !== "number" || !Number.isFinite(amount)) {
    return `¥${(0).toFixed(minDigits)}`;
  }
  const factor = 10 ** maxDigits;
  const rounded = Math.round((amount + Number.EPSILON) * factor) / factor;
  const fixed = rounded.toFixed(maxDigits);
  const trimmed = fixed.replace(/0+$/, "");
  const dotIdx = trimmed.indexOf(".");
  const decimals = dotIdx === -1 ? 0 : trimmed.length - dotIdx - 1;
  if (decimals <= minDigits) {
    return `¥${rounded.toFixed(minDigits)}`;
  }
  return `¥${trimmed}`;
}

/**
 * Return the authenticated user's native 1:1 CNY balance, or `null` when unavailable.
 */
export function getSessionBalanceCny(
  session: ZhudongSessionSnapshot | null | undefined,
): number | null {
  if (!session || !session.authenticated || !session.user) return null;
  if (
    typeof session.user.balance === "number" &&
    Number.isFinite(session.user.balance)
  ) {
    return session.user.balance;
  }
  if (
    typeof session.user.quotaCny === "number" &&
    Number.isFinite(session.user.quotaCny)
  ) {
    return session.user.quotaCny;
  }
  return null;
}

export function isAccountAuthMode(
  mode: ZhudongAuthMode | null | undefined,
): boolean {
  return (
    mode === "password_jwt" ||
    mode === "personal_api_key" ||
    mode === "legacy_pat"
  );
}

export function isJwtAuthMode(
  mode: ZhudongAuthMode | null | undefined,
): boolean {
  return mode === "password_jwt";
}

export function isModelPlazaAuthMode(
  mode: ZhudongAuthMode | null | undefined,
): boolean {
  return mode === "password_jwt" || mode === "personal_api_key";
}

/**
 * Returns true when `ZhudongPricingSnapshot.source` comes directly from live
 * Sub2API responses (`"live"` from model-plaza/available groups, or
 * `"public_meta"` from `/api/v1/public/status-meta`). Never returns true for
 * offline `"fallback"`.
 */
export function isServerPricingSource(
  source: string | null | undefined,
): boolean {
  return source === "live" || source === "public_meta";
}

/**
 * Returns true when a group uses unlimited/included subscription billing rather
 * than pay-as-you-go token multiplier billing (Sub2API returns rate_multiplier=1
 * on subscription-only groups such as `deepseek不限量卡专属`).
 */
export function isSubscriptionGroup(
  group:
    | {
        isSubscription?: boolean | null;
        billingType?: string | null;
        subscriptionType?: string | null;
      }
    | null
    | undefined,
): boolean {
  if (!group) return false;
  if (group.isSubscription === true) return true;
  if (group.billingType?.trim().toLowerCase() === "subscription") return true;
  if (group.subscriptionType?.trim().toLowerCase() === "subscription") {
    return true;
  }
  return false;
}

export function canWriteKeysWithSession(
  session: ZhudongSessionSnapshot | null | undefined,
): boolean {
  if (!session?.authenticated) return false;
  if (session.authMode === "password_jwt") return true;
  if (session.authMode === "personal_api_key") {
    return Boolean(session.allowApiKeyWrite);
  }
  return false;
}

export function getAuthModeLabel(
  mode: ZhudongAuthMode | null | undefined,
): string {
  switch (mode) {
    case "password_jwt":
      return "账密会话";
    case "personal_api_key":
      return "个人接口密钥";
    case "api_key":
      return "单 Key 极速";
    case "legacy_pat":
      return "旧版令牌（待升级）";
    default:
      return "未登录";
  }
}

/**
 * Parse classified Rust IPC errors formatted as `[CODE] message` (with optional `Retry-After: Ns`).
 */
export function parseZhudongError(error: unknown): ZhudongParsedError {
  const raw =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : extractErrorMessage(error) || (error == null ? "" : String(error));
  const trimmed = raw.trim();
  const codeMatch = /^\[([A-Z0-9_]+)\]\s*(.*)$/s.exec(trimmed);
  const code = codeMatch ? codeMatch[1] : null;
  const message = (codeMatch ? codeMatch[2] : trimmed).trim() || trimmed;
  const retryMatch = /Retry-After:\s*(\d+)\s*s?/i.exec(trimmed);
  const retryAfterSeconds = retryMatch
    ? Number.parseInt(retryMatch[1], 10)
    : null;
  return {
    code,
    message,
    retryAfterSeconds:
      retryAfterSeconds !== null && Number.isFinite(retryAfterSeconds)
        ? retryAfterSeconds
        : null,
    raw: trimmed,
  };
}

export const zhudongApi = {
  // === Auth & Session ===
  async getSession(): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>("zhudong_get_session");
  },

  async loginWithPassword(
    input: PasswordLoginInput,
  ): Promise<PasswordLoginResult> {
    return await invoke<PasswordLoginResult>("zhudong_login_with_password", {
      input,
    });
  },

  async loginWith2fa(
    input: TwoFactorLoginInput,
  ): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>("zhudong_login_with_2fa", {
      input,
    });
  },

  async loginWithPersonalApiKey(
    input: PersonalApiKeyLoginInput,
  ): Promise<ZhudongSessionSnapshot> {
    return await invoke<ZhudongSessionSnapshot>(
      "zhudong_login_with_personal_api_key",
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

  // === Public Settings, Status Meta, Monitor & Pricing ===
  async getSiteStatus(baseUrl?: string): Promise<ZhudongSiteStatus> {
    return await invoke<ZhudongSiteStatus>("zhudong_get_site_status", {
      ...(baseUrl ? { baseUrl } : {}),
    });
  },

  async getStatusMeta(baseUrl?: string): Promise<Sub2StatusMeta> {
    return await invoke<Sub2StatusMeta>("zhudong_get_status_meta", {
      ...(baseUrl ? { baseUrl } : {}),
    });
  },

  async getChannelMonitorSnapshot(
    baseUrl?: string,
  ): Promise<Sub2ChannelMonitorSnapshot> {
    return await invoke<Sub2ChannelMonitorSnapshot>(
      "zhudong_get_channel_monitor_snapshot",
      {
        ...(baseUrl ? { baseUrl } : {}),
      },
    );
  },

  async listAvailableGroups(): Promise<Sub2AvailableGroup[]> {
    return await invoke<Sub2AvailableGroup[]>("zhudong_list_available_groups");
  },

  async fetchModelPlaza(): Promise<Sub2ModelPlazaResponse> {
    return await invoke<Sub2ModelPlazaResponse>("zhudong_fetch_model_plaza");
  },

  async fetchPricing(): Promise<ZhudongPricingSnapshot> {
    return await invoke<ZhudongPricingSnapshot>("zhudong_fetch_pricing");
  },

  // === API Keys CRUD, Rotation, Verification & Local Plaintext Vault ===
  async listTokens(
    params?: ZhudongTokenListQuery,
  ): Promise<ZhudongTokenListResponse> {
    return await invoke<ZhudongTokenListResponse>("zhudong_list_tokens", {
      ...(params?.page !== undefined ? { page: params.page } : {}),
      ...(params?.size !== undefined ? { size: params.size } : {}),
      ...(params?.search ? { search: params.search } : {}),
      ...(params?.status ? { status: params.status } : {}),
      ...(params?.groupId !== undefined ? { groupId: params.groupId } : {}),
    });
  },

  async getVerificationFactors(): Promise<Sub2VerificationFactors> {
    return await invoke<Sub2VerificationFactors>(
      "zhudong_get_verification_factors",
    );
  },

  async createToken(input: ZhudongCreateTokenInput): Promise<ZhudongToken> {
    return await invoke<ZhudongToken>("zhudong_create_token", { input });
  },

  async updateToken(input: ZhudongUpdateTokenInput): Promise<ZhudongToken> {
    return await invoke<ZhudongToken>("zhudong_update_token", { input });
  },

  async deleteToken(id: number): Promise<boolean> {
    return await invoke<boolean>("zhudong_delete_token", { id });
  },

  async saveLocalTokenSecret(
    id: number,
    apiKey: string,
  ): Promise<ZhudongLocalSecretResult> {
    return await invoke<ZhudongLocalSecretResult>(
      "zhudong_save_local_token_secret",
      { id, apiKey },
    );
  },

  async revealTokenKey(id: number): Promise<string> {
    return await invoke<string>("zhudong_reveal_token_key", { id });
  },

  async updateTokenModelLimits(
    id: number,
    enabled: boolean,
    models: string[],
  ): Promise<Sub2KeyModelLimits> {
    return await invoke<Sub2KeyModelLimits>(
      "zhudong_update_token_model_limits",
      { id, enabled, models },
    );
  },

  async clearTokenModelLimits(id: number): Promise<boolean> {
    return await invoke<boolean>("zhudong_clear_token_model_limits", { id });
  },

  // === Concurrency Boosts, Plans, Subscriptions, Payment & Redeem ===
  async getBoosts(): Promise<Sub2BoostSummary> {
    return await invoke<Sub2BoostSummary>("zhudong_get_boosts");
  },

  async listPlans(): Promise<Sub2PlanItem[]> {
    return await invoke<Sub2PlanItem[]>("zhudong_list_plans");
  },

  async listSubscriptions(): Promise<Sub2SubscriptionOverview> {
    return await invoke<Sub2SubscriptionOverview>("zhudong_list_subscriptions");
  },

  async balancePaySubscription(
    planId: number,
  ): Promise<Sub2BalancePurchaseResult> {
    return await invoke<Sub2BalancePurchaseResult>(
      "zhudong_balance_pay_subscription",
      { planId },
    );
  },

  async getPaymentConfig(): Promise<Sub2PaymentConfig> {
    return await invoke<Sub2PaymentConfig>("zhudong_get_payment_config");
  },

  async createPaymentOrder(
    input: Sub2CreatePaymentOrderInput,
  ): Promise<Sub2PaymentOrderResult> {
    return await invoke<Sub2PaymentOrderResult>(
      "zhudong_create_payment_order",
      { input },
    );
  },

  async getPaymentOrder(orderId: number): Promise<Sub2PaymentOrderResult> {
    return await invoke<Sub2PaymentOrderResult>("zhudong_get_payment_order", {
      orderId,
    });
  },

  async verifyPaymentOrder(
    outTradeNo: string,
  ): Promise<Sub2PaymentOrderResult> {
    return await invoke<Sub2PaymentOrderResult>(
      "zhudong_verify_payment_order",
      { outTradeNo },
    );
  },

  async cancelPaymentOrder(orderId: number): Promise<boolean> {
    return await invoke<boolean>("zhudong_cancel_payment_order", { orderId });
  },

  async redeemCode(key: string): Promise<ZhudongTopupResult> {
    return await invoke<ZhudongTopupResult>("zhudong_redeem_code", { key });
  },

  async getRedeemHistory(
    page?: number,
    pageSize?: number,
    redeemType?: string,
  ): Promise<Sub2RedeemHistoryPage> {
    return await invoke<Sub2RedeemHistoryPage>("zhudong_get_redeem_history", {
      ...(page !== undefined ? { page } : {}),
      ...(pageSize !== undefined ? { pageSize } : {}),
      ...(redeemType ? { redeemType } : {}),
    });
  },

  // === Usage & sk- Probe ===
  async fetchUsageSnapshot(
    params?: Sub2UsageSnapshotQuery,
  ): Promise<Sub2UsageSnapshot> {
    return await invoke<Sub2UsageSnapshot>("zhudong_fetch_usage_snapshot", {
      ...(params?.startDate ? { startDate: params.startDate } : {}),
      ...(params?.endDate ? { endDate: params.endDate } : {}),
      ...(params?.timezone ? { timezone: params.timezone } : {}),
    });
  },

  async fetchLogs(input?: ZhudongLogsQuery): Promise<ZhudongLogsPage> {
    return await invoke<ZhudongLogsPage>("zhudong_fetch_logs", {
      ...(input ? { input } : {}),
    });
  },

  async probeApiKey(apiKey?: string): Promise<ZhudongKeyBilling> {
    return await invoke<ZhudongKeyBilling>("zhudong_probe_api_key", {
      ...(apiKey ? { apiKey } : {}),
    });
  },

  // === Bridge, Launcher & Desktop Clients ===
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

  // === Tauri Event Listeners ===
  async onAuthChanged(
    handler: (payload: unknown) => void,
  ): Promise<UnlistenFn> {
    return await listen("zhudong-auth-changed", (event) => {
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
