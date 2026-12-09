import { invoke, Channel } from "@tauri-apps/api/core";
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
  type ChatStreamResult,
  type ConversationDetail,
  type ConversationSummary,
  type ProviderProfile,
  type ProviderSaveReq,
  type ProviderTestReq,
  type ProviderTestResult,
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

export function toAppError(error: unknown): AppErrorPayload {
  if (
    typeof error === "object" &&
    error !== null &&
    "code" in error &&
    "message" in error
  ) {
    const candidate = error as Partial<AppErrorPayload>;
    return {
      code: String(candidate.code ?? "unknown"),
      message: String(candidate.message ?? "Неизвестная ошибка"),
      retryable: Boolean(candidate.retryable),
    };
  }
  return {
    code: "unknown",
    message: error instanceof Error ? error.message : String(error),
    retryable: false,
  };
}

export const ipc = {
  workspaceGet: () => (isTauri() ? invoke<string | null>("workspace_get") : Promise.resolve(null)),
  workspaceSet: (path: string | null) => invoke<string | null>("workspace_set", { path }),
  toolRespond: (streamId: string, callId: string, approve: boolean, command?: string) =>
    invoke<void>("chat_tool_respond", { streamId, callId, approve, command }),
  rollbackEdit: (editId: string) => invoke<void>("fs_rollback_edit", { editId }),
  mcpList: () => (isTauri() ? invoke<McpServer[]>("mcp_list") : Promise.resolve([])),
  mcpSave: (request: McpSaveRequest) => invoke("mcp_save", { request }),
  mcpDelete: (id: string) => invoke("mcp_delete", { id }),
  searchSettingsGet: () =>
    isTauri() ? invoke<string | null>("web_search_settings_get") : Promise.resolve(null),
  searchSettingsSet: (searxngUrl: string | null) =>
    invoke("web_search_settings_set", { searxngUrl }),
  appInfo: async (): Promise<AppInfo> => {
    if (!isTauri()) {
      return {
        name: "Toku",
        version: "0.1.0",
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
    if (!isTauri()) throw new Error("Установка движка доступна в приложении.");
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
    if (!isTauri()) throw new Error("Разбор GGUF доступен в приложении.");
    return invoke<GgufMetadata>("gguf_inspect", { path });
  },

  modelsImport: async (
    paths: string[],
    mmprojPath: string | null = null,
  ): Promise<LocalModel[]> => {
    if (!isTauri()) throw new Error("Импорт моделей доступен в приложении.");
    return invoke<LocalModel[]>("models_import", { paths, mmprojPath });
  },

  modelsList: async (): Promise<LocalModel[]> => {
    if (!isTauri()) return [];
    return invoke<LocalModel[]>("models_list");
  },

  modelsDelete: async (modelId: string, deleteFiles: boolean): Promise<DeleteReport> => {
    if (!isTauri()) throw new Error("Удаление моделей доступно в приложении.");
    return invoke<DeleteReport>("models_delete", { modelId, deleteFiles });
  },

  hfSearch: async (query: string, limit = 24): Promise<HfSearchResult[]> => {
    if (!isTauri()) throw new Error("Каталог Hugging Face доступен в приложении.");
    return invoke<HfSearchResult[]>("hf_search", { query, limit });
  },

  hfRepoFiles: async (repo: string): Promise<ModelFile[]> => {
    if (!isTauri()) throw new Error("Каталог Hugging Face доступен в приложении.");
    return invoke<ModelFile[]>("hf_repo_files", { repo });
  },
  hfAssess: async (repo: string): Promise<RepoAssessment> => {
    if (!isTauri()) {
      throw new Error("Оценка моделей доступна в приложении Toku.");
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
    if (!isTauri()) throw new Error("Загрузка моделей доступна в приложении.");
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
    if (!isTauri()) throw new Error("План запуска доступен в приложении.");
    return invoke<LaunchPlan>("model_plan", {
      modelId,
      requestedCtx: requestedCtx ?? null,
      preferredBackend: preferredBackend ?? null,
    });
  },

  engineStart: async (modelId: string): Promise<EngineStatus> => {
    if (!isTauri()) throw new Error("Запуск модели доступен в приложении.");
    return invoke<EngineStatus>("engine_start", { modelId });
  },

  providersList: async (): Promise<ProviderProfile[]> => {
    if (!isTauri()) return [];
    return invoke<ProviderProfile[]>("providers_list");
  },

  providerSave: async (req: ProviderSaveReq): Promise<ProviderProfile> => {
    if (!isTauri()) throw new Error("Провайдеры доступны в приложении.");
    return invoke<ProviderProfile>("provider_save", { req });
  },

  providerDelete: async (providerId: string): Promise<void> => {
    if (!isTauri()) return;
    await invoke("provider_delete", { id: providerId });
  },

  providerTest: async (req: ProviderTestReq): Promise<ProviderTestResult> => {
    if (!isTauri()) throw new Error("Проверка провайдера доступна в приложении.");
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
    if (!isTauri()) throw new Error("История чатов доступна в приложении.");
    return invoke<ConversationDetail>("chat_get", { id: conversationId });
  },

  chatRename: async (
    conversationId: string,
    title: string,
  ): Promise<void> => {
    if (!isTauri()) throw new Error("История чатов доступна в приложении.");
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
    if (!isTauri()) throw new Error("История чатов доступна в приложении.");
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
    if (!isTauri()) throw new Error("Стриминг чата доступен в приложении.");
    const channel = new Channel<ChatEvent>();
    channel.onmessage = onEvent;
    return invoke<ChatStreamResult>("chat_stream", { req, onEvent: channel });
  },

  chatAbort: async (streamId: string): Promise<void> => {
    if (!isTauri()) return;
    await invoke("chat_abort", { streamId });
  },
};
