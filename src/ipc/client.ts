import { invoke, Channel } from "@tauri-apps/api/core";
import { getActiveLocale, tr } from "@/i18n";
import type { TKey } from "@/i18n";
import type { DeleteReport, RecommendedModel, RepoAssessment } from "./contracts";
import {
  DEFAULT_SETTINGS,
  NOT_INSTALLED,
  type AppErrorPayload,
  type AppInfo,
  type EngineCapabilities,
  type EngineInstall,
  type EngineSpecView,
  type EngineStatus,
  type GgufMetadata,
  type HardwareReport,
  type ResourceSnapshot,
  type HfSearchResult,
  type InstallProgress,
  type McpSaveRequest,
  type McpServer,
  type LaunchPlan,
  type LocalModel,
  type ModelFile,
  type Settings,
  type DownloadProgress,
  type DownloadRequest,
  type ChatEvent,
  type ChatStreamReq,
  type PdfText,
  type ChatStreamResult,
  type ConversationDetail,
  type ConversationSummary,
  type ProviderProfile,
  type ProviderSaveReq,
  type ProviderTestReq,
  type ProviderTestResult,
  type SkillSaveRequest,
  type SkillView,
} from "./contracts";

const SETTINGS_KEY = "toku.settings.v1";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/**
 * Browser preview fallback. The Vite dev server is used for visual QA, where
 * Tauri's IPC bridge is absent; settings persist to localStorage instead so
 * the shell stays fully interactive.
 */
function browserSettingsGet(): Settings {
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    if (!raw) return { ...DEFAULT_SETTINGS };
    return { ...DEFAULT_SETTINGS, ...(JSON.parse(raw) as Partial<Settings>) };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

function browserSettingsSet(next: Settings): Settings {
  const saved: Settings = {
    ...next,
    revision: next.revision + 1,
  };
  localStorage.setItem(SETTINGS_KEY, JSON.stringify(saved));
  return saved;
}

const CODE_KEYS: Record<string, TKey> = {
  db_error: "errors.db",
  download_failed: "errors.downloadFailed",
  engine_install: "errors.engineInstall",
  gguf_invalid: "errors.ggufInvalid",
  hf_auth_required: "errors.hfAuth",
  internal_error: "errors.internal",
  invalid_model: "errors.invalidModel",
};

const CYRILLIC = /[\u0400-\u04FF]/;

const LOCALIZED_ERROR_KEYS: Record<string, TKey> = {
  pdf_too_large: "errors.pdfTooLarge",
  pdf_too_many_pages: "errors.pdfTooManyPages",
  pdf_encrypted: "errors.pdfEncrypted",
  pdf_no_text: "errors.pdfNoText",
  pdf_invalid: "errors.pdfInvalid",
  pdf_busy: "errors.pdfBusy",
  pdf_cloud_confirmation: "errors.pdfCloudConfirmation",
  pdf_context_limit: "errors.pdfContextLimit",
  engine_force_confirmation: "errors.engineForceConfirmation",
  engine_not_installed: "errors.engineNotInstalled",
  engine_probe: "errors.engineProbe",
  engine_busy: "errors.engineBusy",
  engine_stop: "errors.engineStop",
  gguf_incomplete: "errors.ggufIncomplete",
  invalid_model_layers: "errors.invalidModelLayers",
  invalid_model_metadata: "errors.invalidModelMetadata",
  memory_insufficient: "errors.memory",
  model_not_found: "errors.modelNotFound",
  model_projector_missing: "errors.modelProjectorMissing",
};

function errorText(code: string, message: string): string {
  const key = LOCALIZED_ERROR_KEYS[code];
  if (key) return tr(key);
  // Keep older localized backend messages out of the English UI.
  if (getActiveLocale() === "en" && CYRILLIC.test(message)) {
    return tr(CODE_KEYS[code] ?? "errors.generic");
  }
  return message;
}

export function toAppError(error: unknown): AppErrorPayload {
  if (
    typeof error === "object" &&
    error !== null &&
    "code" in error &&
    "message" in error
  ) {
    const candidate = error as Partial<AppErrorPayload>;
    const code = String(candidate.code ?? "unknown");
    const message = String(candidate.message ?? tr("errors.generic"));
    return {
      code,
      message: errorText(code, message),
      retryable: Boolean(candidate.retryable),
    };
  }
  const message = error instanceof Error ? error.message : String(error);
  return {
    code: "unknown",
    message: error instanceof Error ? errorText("unknown", message) : tr("errors.generic"),
    retryable: false,
  };
}

export const ipc = {
  pdfExtract: (bytes: ArrayBuffer) => invoke<PdfText>("pdf_extract", bytes),
  workspaceGet: () => (isTauri() ? invoke<string | null>("workspace_get") : Promise.resolve(null)),
  workspaceSet: (path: string | null) => invoke<string | null>("workspace_set", { path }),
  toolRespond: (streamId: string, callId: string, approve: boolean, command?: string) =>
    invoke<void>("chat_tool_respond", { streamId, callId, approve, command }),
  rollbackEdit: (editId: string) => invoke<void>("fs_rollback_edit", { editId }),
  mcpList: () => (isTauri() ? invoke<McpServer[]>("mcp_list") : Promise.resolve([])),
  mcpSave: (request: McpSaveRequest) => invoke("mcp_save", { request }),
  mcpDelete: (id: string) => invoke("mcp_delete", { id }),
  skillsList: () => (isTauri() ? invoke<SkillView[]>("skills_list") : Promise.resolve([])),
  skillsSave: (request: SkillSaveRequest) => invoke<SkillView>("skills_save", { req: request }),
  skillsDelete: (id: string) => invoke("skills_delete", { id }),
  skillsSetEnabled: (id: string, enabled: boolean) =>
    invoke("skills_set_enabled", { id, enabled }),
  skillsImport: (path: string) => invoke<SkillView>("skills_import", { path }),
  searchSettingsGet: () =>
    isTauri() ? invoke<string | null>("web_search_settings_get") : Promise.resolve(null),
  searchSettingsSet: (searxngUrl: string | null) =>
    invoke("web_search_settings_set", { searxngUrl }),
  appInfo: async (): Promise<AppInfo> => {
    if (!isTauri()) {
      return {
        name: "Toku",
        version: "0.3.0",
        tauriVersion: "browser-preview",
        platform: navigator.platform || "web",
      };
    }
    return invoke<AppInfo>("app_info");
  },

  settingsGet: async (): Promise<Settings> => {
    if (!isTauri()) return browserSettingsGet();
    return invoke<Settings>("settings_get");
  },

  settingsSet: async (settings: Settings): Promise<Settings> => {
    if (!isTauri()) return browserSettingsSet(settings);
    return invoke<Settings>("settings_set", { settings });
  },

  /** Hardware probing is native-only; browser preview returns null. */
  resourceSnapshot: () => (isTauri() ? invoke<ResourceSnapshot>("resource_snapshot") : Promise.resolve(null)),

  hardwareDetect: async (): Promise<HardwareReport | null> => {
    if (!isTauri()) return null;
    return invoke<HardwareReport>("detect_hardware");
  },

  engineSpecs: async (): Promise<EngineSpecView[]> => {
    if (!isTauri()) return [];
    return invoke<EngineSpecView[]>("engine_specs");
  },

  engineStatus: async (): Promise<EngineStatus> => {
    if (!isTauri()) return NOT_INSTALLED;
    return invoke<EngineStatus>("engine_status");
  },

  engineInstall: async (
    specId: string,
    onProgress: (progress: InstallProgress) => void,
  ): Promise<EngineInstall> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    const onEvent = new Channel<InstallProgress>();
    onEvent.onmessage = onProgress;
    return invoke<EngineInstall>("engine_install", { specId, onEvent });
  },

  engineCapabilities: async (): Promise<EngineCapabilities | null> => {
    if (!isTauri()) return null;
    return invoke<EngineCapabilities>("engine_capabilities");
  },

  engineStop: async (): Promise<EngineStatus> => {
    if (!isTauri()) return NOT_INSTALLED;
    return invoke<EngineStatus>("engine_stop");
  },

  ggufInspect: async (path: string): Promise<GgufMetadata> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<GgufMetadata>("gguf_inspect", { path });
  },

  modelsImport: async (
    paths: string[],
    mmprojPath: string | null = null,
  ): Promise<LocalModel[]> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<LocalModel[]>("models_import", { paths, mmprojPath });
  },

  modelsList: async (): Promise<LocalModel[]> => {
    if (!isTauri()) return [];
    return invoke<LocalModel[]>("models_list");
  },

  modelsDelete: async (modelId: string, deleteFiles: boolean): Promise<DeleteReport> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<DeleteReport>("models_delete", { modelId, deleteFiles });
  },

  hfSearch: async (query: string, limit = 24): Promise<HfSearchResult[]> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<HfSearchResult[]>("hf_search", { query, limit });
  },

  hfRepoFiles: async (repo: string): Promise<ModelFile[]> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<ModelFile[]>("hf_repo_files", { repo });
  },
  hfAssess: async (repo: string): Promise<RepoAssessment> => {
    if (!isTauri()) {
      throw new Error(tr("errors.desktopOnly"));
    }
    return invoke<RepoAssessment>("hf_assess", { repo });
  },
  hfRecommended: async (): Promise<RecommendedModel[]> => {
    if (!isTauri()) return [];
    return invoke<RecommendedModel[]>("hf_recommended");
  },

  downloadModel: async (
    req: DownloadRequest,
    onProgress: (progress: DownloadProgress) => void,
  ): Promise<LocalModel> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    const onEvent = new Channel<DownloadProgress>();
    onEvent.onmessage = onProgress;
    return invoke<LocalModel>("download_model", { req, onEvent });
  },

  downloadPause: async (downloadId: string): Promise<boolean> => {
    if (!isTauri()) return false;
    return invoke<boolean>("download_pause", { downloadId });
  },

  downloadCancel: async (downloadId: string): Promise<boolean> => {
    if (!isTauri()) return false;
    return invoke<boolean>("download_cancel", { downloadId });
  },

  modelPlan: async (
    modelId: string,
    requestedCtx?: number,
    preferredBackend?: string,
  ): Promise<LaunchPlan> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<LaunchPlan>("model_plan", {
      modelId,
      requestedCtx: requestedCtx ?? null,
      preferredBackend: preferredBackend ?? null,
    });
  },

  engineStart: async (modelId: string, confirmForce = false): Promise<EngineStatus> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<EngineStatus>("engine_start", { modelId, confirmForce });
  },

  providersList: async (): Promise<ProviderProfile[]> => {
    if (!isTauri()) return [];
    return invoke<ProviderProfile[]>("providers_list");
  },

  providerSave: async (req: ProviderSaveReq): Promise<ProviderProfile> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<ProviderProfile>("provider_save", { req });
  },

  providerDelete: async (providerId: string): Promise<void> => {
    if (!isTauri()) return;
    await invoke("provider_delete", { id: providerId });
  },

  providerTest: async (req: ProviderTestReq): Promise<ProviderTestResult> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<ProviderTestResult>("provider_test", { req });
  },

  hfTokenStatus: async (): Promise<boolean> => {
    if (!isTauri()) return false;
    return invoke<boolean>("hf_token_status");
  },

  hfTokenSet: async (token: string | null): Promise<boolean> => {
    if (!isTauri()) return false;
    return invoke<boolean>("hf_token_set", { token });
  },

  chatsList: async (): Promise<ConversationSummary[]> => {
    if (!isTauri()) return [];
    return invoke<ConversationSummary[]>("chats_list");
  },

  chatGet: async (conversationId: string): Promise<ConversationDetail> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<ConversationDetail>("chat_get", { id: conversationId });
  },

  chatRename: async (
    conversationId: string,
    title: string,
  ): Promise<void> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    await invoke("chat_rename", { id: conversationId, title });
  },

  chatDelete: async (conversationId: string): Promise<void> => {
    if (!isTauri()) return;
    await invoke("chat_delete", { id: conversationId });
  },

  chatEditMessage: async (
    conversationId: string,
    messageId: string,
    content: string,
  ): Promise<ConversationDetail> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    return invoke<ConversationDetail>("chat_edit_message", {
      conversationId,
      messageId,
      content,
    });
  },

  chatStream: async (
    req: ChatStreamReq,
    onEvent: (event: ChatEvent) => void,
  ): Promise<ChatStreamResult> => {
    if (!isTauri()) throw new Error(tr("errors.desktopOnly"));
    const channel = new Channel<ChatEvent>();
    channel.onmessage = onEvent;
    return invoke<ChatStreamResult>("chat_stream", { req, onEvent: channel });
  },

  chatAbort: async (streamId: string): Promise<void> => {
    if (!isTauri()) return;
    await invoke("chat_abort", { streamId });
  },
};
