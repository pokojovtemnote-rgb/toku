export interface AppInfo {
  name: string;
  version: string;
  tauriVersion: string;
  platform: string;
}

export type UiScale = "compact" | "normal" | "large";

export type MemoryKind = "dedicated" | "unified" | "shared";
export type ProbeState = "verified" | "partial" | "unknown";
export type HardwareConfidence = "high" | "medium" | "low";

export interface GpuReport {
  id: string;
  name: string;
  backends: string[];
  memoryKind: MemoryKind;
  totalBytes: number | null;
  freeBytes: number | null;
  driverVersion: string | null;
  probeState: ProbeState;
  discrete: boolean;
  hardwareId: string | null;
}

export interface HardwareReport {
  os: string;
  arch: string;
  cpuName: string;
  cpuPhysicalCores: number;
  cpuLogicalCores: number;
  cpuFlags: string[];
  ramTotalBytes: number;
  ramAvailableBytes: number;
  gpus: GpuReport[];
  probedAtMs: number;
  confidence: HardwareConfidence;
}

export interface ResourceSnapshot {
  ramUsedBytes: number;
  ramTotalBytes: number;
  adapters: {
    id: string;
    dedicatedUsedBytes: number | null;
    dedicatedTotalBytes: number | null;
    sharedUsedBytes: number | null;
    sharedTotalBytes: number | null;
  }[];
}

export type EngineBackend = "cuda" | "vulkan" | "cpu" | "metal" | "rocm" | "sycl";
export type EngineState =
  | "notInstalled"
  | "installed"
  | "starting"
  | "ready"
  | "stopping"
  | "failed";
export type InstallPhase =
  | "resolve"
  | "download"
  | "verify"
  | "extract"
  | "activate"
  | "done"
  | "failed";

export interface EngineSpecView {
  id: string;
  backend: EngineBackend;
  priority: number;
  minDriver: string | null;
  sizeBytes: number;
  installed: boolean;
  recommended: boolean;
  executable: string;
}

export interface EngineInstall {
  specId: string;
  backend: EngineBackend;
  path: string;
  executable: string;
  version: string;
  installedAtMs: number;
  sizeBytes: number;
}

export interface EngineStatus {
  state: EngineState;
  backend: EngineBackend | null;
  specId: string | null;
  installPath: string | null;
  version: string | null;
  port: number | null;
  modelId: string | null;
  runId: string | null;
  error: string | null;
  startedAtMs: number | null;
  memoryPlan: {
    deviceId: string | null;
    requiredVramBytes: number;
    requiredRamBytes: number;
    ctx: number;
  } | null;
}

export interface InstallProgress {
  phase: InstallPhase;
  asset: string | null;
  received: number;
  total: number;
  percent: number;
  message: string | null;
}

export interface EngineCapabilities {
  version: string;
  nCpuMoe: boolean;
  flashAttn: boolean;
  kvQ80: boolean;
  kvQ40: boolean;
  fit: boolean;
  jinja: boolean;
  reasoningFormat: boolean;
  listDevices: boolean;
  devices: string[];
  helpLen: number;
}

export const NOT_INSTALLED: EngineStatus = {
  state: "notInstalled",
  backend: null,
  specId: null,
  installPath: null,
  version: null,
  port: null,
  modelId: null,
  runId: null,
  error: null,
  startedAtMs: null,
  memoryPlan: null,
};

export interface Settings {
  revision: number;
  ctxLimit: number | null;
  preferredBackend: string | null;
  webProvider: string | null;
  reducedMotionOverride: "system" | "reduce" | null;
  lastModelId: string | null;
  onboardingCompleted: boolean;
  uiScale: UiScale;
  language: "en" | "ru" | null;
  webImages: boolean;
  autoUpdateCheck: boolean;
}

export interface AppErrorPayload {
  code: string;
  message: string;
  retryable: boolean;
}

export const DEFAULT_SETTINGS: Settings = {
  revision: 1,
  ctxLimit: null,
  preferredBackend: null,
  webProvider: null,
  reducedMotionOverride: null,
  lastModelId: null,
  onboardingCompleted: false,
  uiScale: "normal",
  language: null,
  webImages: true,
  autoUpdateCheck: true,
};

export type FitStatus =
  | "fits_vram"
  | "moe_offload"
  | "partial_ram"
  | "too_large";

export interface QuantEstimate {
  quantId: string;
  label: string;
  sizeBytes: number;
  requiredVramBytes: number;
  requiredRamBytes: number;
  status: FitStatus;
  recommended: boolean;
  qualityReduced: boolean;
}

export interface MmprojEstimate {
  id: string;
  label: string;
  sizeBytes: number;
  recommended: boolean;
}

export interface RepoAssessment {
  repo: string;
  recommendedQuantId: string | null;
  quants: QuantEstimate[];
  recommendedMmprojId: string | null;
  mmprojs: MmprojEstimate[];
  note: string | null;
}

export interface RecommendedModel {
  repo: string;
  name: string;
  reason: string;
  quantId: string | null;
  mmprojId: string | null;
  sizeBytes: number;
  status: FitStatus;
}

export interface DeleteReport {
  verifiedDeleted: boolean;
  freedBytes: number;
  remainingPaths: string[];
  stoppedEngine: boolean;
}

export type ModelSource = "local" | "huggingface" | "external:lmstudio" | "external:ollama" | "external:folder";
export type ModelKind = "dense" | "moe";

export interface GgufMetadata {
  architecture: string;
  name: string | null;
  blockCount: number;
  headCount: number;
  headCountKv: number;
  headDim: number | null;
  embeddingLength: number;
  contextLength: number | null;
  expertCount: number;
  expertUsedCount: number;
  fileType: number | null;
  quantization: string | null;
  splitCount: number | null;
  splitIndex: number | null;
  tensorCount: number;
  metadataCount: number;
  kind: ModelKind;
}

export interface LocalModel {
  id: string;
  name: string;
  architecture: string;
  quantization: string | null;
  sizeBytes: number;
  path: string;
  splitPaths: string[];
  mmprojPath: string | null;
  source: ModelSource;
  sourceRepo: string | null;
  status: "ready" | "unavailable";
  metadata: GgufMetadata;
  createdAtMs: number;
}

export interface HfSearchResult {
  id: string;
  author: string;
  downloads: number;
  likes: number;
  gated: boolean;
  tags: string[];
}

export interface ModelFile {
  filename: string;
  sizeBytes: number;
  sha256: string | null;
  quantization: string | null;
  splitIndex: number | null;
  splitCount: number | null;
  kind: "model" | "mmproj";
}

export type DownloadPhase =
  | "connecting"
  | "downloading"
  | "verifying"
  | "done"
  | "paused"
  | "failed"
  | "cancelled";

export interface DownloadProgress {
  downloadId: string;
  repo: string;
  filename: string;
  fileIndex: number;
  fileCount: number;
  received: number;
  total: number;
  percent: number;
  bytesPerSec: number;
  phase: DownloadPhase;
  message: string | null;
}

export interface DownloadRequest {
  repo: string;
  files: string[];
  mmproj: string | null;
  modelName: string | null;
}

export interface SpeedRange {
  minTokS: number;
  maxTokS: number;
}

export type PlanReason =
  | { code: "contextReduced"; requested: number; actual: number }
  | { code: "memoryTight" | "moeUnsupported" | "gpuUnavailable" | "cpuProfile" }
  | { code: "layersOffloaded"; gpuLayers: number; totalLayers: number }
  | { code: "moeOffloaded"; cpuLayers: number };

export interface LaunchPlan {
  planId: string;
  modelId: string;
  backend: string;
  deviceId: string | null;
  nGpuLayers: number;
  nCpuMoe: number | null;
  flashAttn: boolean;
  kvTypeK: string;
  kvTypeV: string;
  ctx: number;
  batch: number;
  uBatch: number;
  parallel: number;
  threads: number;
  weightBytes: number;
  kvBytes: number;
  requiredRamBytes: number;
  requiredVramBytes: number;
  provisional: boolean;
  force: boolean;
  warning: string | null;
  reasons: PlanReason[];
  speedRange: SpeedRange | null;
}

// ---------- Phase 5: providers, streaming chat, history ----------

export type ProviderProtocol = "openai" | "anthropic";

export interface ProviderProfile {
  id: string;
  preset: string;
  name: string;
  baseUrl: string;
  protocol: ProviderProtocol;
  enabledModels: string[];
  supportsVision: boolean;
  hasKey: boolean;
}

export interface ProviderSaveReq {
  id: string | null;
  preset: string;
  name: string;
  baseUrl: string;
  protocol: ProviderProtocol;
  /** null = keep the stored key, "" = delete it. */
  apiKey: string | null;
  enabledModels: string[];
  supportsVision: boolean;
}

export interface ProviderModel {
  id: string;
  name: string;
}

export interface ProviderTestReq {
  providerId: string | null;
  preset: string;
  baseUrl: string;
  protocol: ProviderProtocol;
  /** null = use the key stored for providerId. */
  apiKey: string | null;
}

export interface ProviderTestResult {
  models: ProviderModel[];
  warning: string | null;
}

export type ModelTarget =
  | { kind: "local"; modelId: string; modelName: string; supportsVision: boolean }
  | {
      kind: "provider";
      providerId: string;
      providerName: string;
      preset: string;
      modelId: string;
      modelName: string;
      supportsVision: boolean;
    };

export interface ImageAttachment {
  id: string;
  kind: "image";
  mime: string;
  name: string;
  dataBase64: string;
}

export interface TextAttachment {
  id: string;
  kind: "text";
  mime: string;
  name: string;
  text: string;
}

export interface PdfText {
  text: string;
  pageCount: number;
  truncated: boolean;
}

export interface PdfAttachment extends PdfText {
  id: string;
  kind: "pdf";
  name: string;
}

export type ChatAttachment = ImageAttachment | TextAttachment | PdfAttachment;

export type ChatRole = "system" | "user" | "assistant";

export interface ChatTurn {
  role: ChatRole;
  content: string;
  reasoning?: string | null;
  attachments?: ChatAttachment[];
}

export interface ChatStreamReq {
  streamId: string;
  conversationId: string | null;
  target: ModelTarget;
  /** Full visible history including the new user turn. */
  messages: ChatTurn[];
  confirmPdfProviderId?: string | null;
  temperature?: number | null;
  maxTokens?: number | null;
  tools?: Record<ToolId, boolean>;
  /** Enabled skill ids selected for this chat. */
  skills?: string[];
}

export type SkillSource = "global" | "project";

export interface SkillView {
  id: string;
  name: string;
  description: string;
  source: SkillSource;
  enabled: boolean;
  instructions: string;
  tokens: number;
}

export interface SkillSaveRequest {
  id?: string | null;
  name: string;
  description: string;
  instructions: string;
}

export type ToolId = "web" | "files" | "terminal" | "mcp";
export type ToolApproval =
  | { kind: "edit"; editId: string; path: string; diff: string }
  | { kind: "terminal"; command: string; cwd: string; danger: boolean; unconfined?: boolean }
  | { kind: "mcp"; server: string; tool: string };
export type ToolStatus = "running" | "waiting" | "success" | "error" | "rejected" | "cancelled" | "rolledBack";

interface ToolEventBase {
  streamId: string;
  callId: string;
  name: string;
}

export type ToolEvent =
  | (ToolEventBase & { type: "toolCall"; arguments: unknown })
  | (ToolEventBase & { type: "toolApprovalRequired"; approval: ToolApproval })
  | (ToolEventBase & {
      type: "toolResult";
      result: unknown;
      display?: unknown;
      status: Exclude<ToolStatus, "running" | "waiting" | "rolledBack">;
      durationMs: number;
    });

export type McpTransport =
  | { type: "stdio"; command: string; args: string[]; env: Record<string, string> }
  | { type: "http"; url: string; headers: Record<string, string> };

export interface McpSaveRequest {
  id?: string;
  name: string;
  enabled: boolean;
  transport: McpTransport;
  allowedTools: string[];
  token?: string | null;
}

export interface McpServer extends Omit<McpSaveRequest, "id" | "token"> {
  id: string;
  hasToken?: boolean;
  tools: Array<{ name: string; description?: string; inputSchema?: unknown }>;
  status: "connected" | "disabled" | "error";
  error?: string | null;
}

export interface ChatMessage {
  id: string;
  conversationId: string;
  role: ChatRole;
  content: string;
  reasoning: string | null;
  modelLabel: string | null;
  providerId: string | null;
  ttftMs: number | null;
  tokPerSec: number | null;
  promptTokens: number | null;
  completionTokens: number | null;
  attachments: ChatAttachment[];
  toolSteps?: unknown[];
  createdAtMs: number;
}

export interface ConversationSummary {
  id: string;
  title: string;
  createdAtMs: number;
  updatedAtMs: number;
  messageCount: number;
}

export interface ConversationDetail extends ConversationSummary {
  messages: ChatMessage[];
}

export type ChatEvent =
  | ToolEvent
  | {
      type: "start";
      conversationId: string;
      userMessageId: string;
      assistantMessageId: string;
    }
  | { type: "reasoning"; delta: string }
  | { type: "delta"; delta: string }
  | { type: "usage"; promptTokens: number; completionTokens: number }
  | {
      type: "done";
      message: ChatMessage;
      conversation: ConversationSummary;
      ttftMs: number;
      tokPerSec: number;
    }
  | {
      type: "aborted";
      message: ChatMessage;
      conversation: ConversationSummary;
      ttftMs: number | null;
      tokPerSec: number | null;
    }
  | { type: "error"; code: string; message: string; retryable: boolean };

export interface ChatStreamResult {
  conversationId: string;
  assistantMessageId: string;
}
