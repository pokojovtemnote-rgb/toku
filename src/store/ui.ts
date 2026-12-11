import type { ConfirmFn } from "@/components/ConfirmProvider";
import { startModel } from "@/lib/startModel";
import { create } from "zustand";
import { open } from "@tauri-apps/plugin-dialog";
import { tr } from "@/i18n";
import { ipc, toAppError } from "@/ipc/client";
import {
  DEFAULT_SETTINGS,
  NOT_INSTALLED,
  type ChatAttachment,
  type ChatEvent,
  type ChatMessage,
  type ChatTurn,
  type ConversationSummary,
  type DownloadProgress,
  type DownloadRequest,
  type EngineCapabilities,
  type EngineSpecView,
  type EngineStatus,
  type HardwareReport,
  type InstallProgress,
  type LocalModel,
  type ModelTarget,
  type ProviderProfile,
  type Settings,
  type ToolApproval,
  type ToolEvent,
  type ToolId,
  type ToolStatus,
} from "@/ipc/contracts";

export type { ToolId } from "@/ipc/contracts";
export type ViewId = "chat" | "models" | "settings";

export interface ToolStep {
  streamId: string;
  callId: string;
  name: string;
  messageId: string;
  arguments?: unknown;
  approval?: ToolApproval;
  result?: unknown;
  display?: unknown;
  status: ToolStatus;
  durationMs?: number;
}

export interface ChatMetrics {
  ttftMs: number | null;
  tokPerSec: number | null;
  promptTokens: number | null;
  completionTokens: number | null;
  samples: number[];
}

export interface StreamingState {
  streamId: string;
  assistantId: string;
  startedAtMs: number;
  firstTokenAtMs: number | null;
  chars: number;
  tokPerSec: number;
  reasoning: boolean;
}

export interface ChatError {
  code: string;
  message: string;
  retryable: boolean;
}

const EMPTY_METRICS: ChatMetrics = {
  ttftMs: null,
  tokPerSec: null,
  promptTokens: null,
  completionTokens: null,
  samples: [],
};

interface UiState {
  view: ViewId;
  sidebarOpen: boolean;
  telemetryOpen: boolean;
  tools: Record<ToolId, boolean>;
  skillsByChat: Record<string, string[]>;
  workspaceRoot: string | null;
  workspaceBusy: boolean;
  toolSteps: ToolStep[];
  chats: ConversationSummary[];
  activeChatId: string | null;
  messages: ChatMessage[];
  chatLoading: boolean;
  streaming: StreamingState | null;
  chatError: ChatError | null;
  metrics: ChatMetrics;
  activeTarget: ModelTarget | null;
  providers: ProviderProfile[];
  selectedModelId: string | null;
  modelHintAt: number | null;
  composing: boolean;
  visionActive: boolean;
  commandOpen: boolean;
  settings: Settings;
  hardware: HardwareReport | null;
  engineSpecs: EngineSpecView[];
  engineStatus: EngineStatus;
  engineProgress: InstallProgress | null;
  modelDownload: DownloadProgress | null;
  downloadRequest: DownloadRequest | null;
  downloadPaused: boolean;
  engineCaps: EngineCapabilities | null;
  models: LocalModel[];
  notice: string | null;
  setView: (view: ViewId) => void;
  toggleSidebar: () => void;
  toggleTelemetry: () => void;
  setTelemetryOpen: (open: boolean) => void;
  loadWorkspace: () => Promise<void>;
  chooseWorkspace: (clear?: boolean) => Promise<boolean>;
  toggleTool: (tool: ToolId) => Promise<void>;
  setChatSkills: (ids: string[]) => void;
  markEditRolledBack: (streamId: string, callId: string) => void;
  newChat: () => void;
  loadChats: () => Promise<void>;
  openChat: (id: string) => Promise<void>;
  deleteChat: (id: string) => Promise<void>;
  renameChat: (id: string, title: string) => Promise<void>;
  sendChat: (text: string, attachments: ChatAttachment[], confirm: ConfirmFn, onAccepted?: () => void) => Promise<boolean>;
  abortChat: () => Promise<void>;
  regenerate: (confirm: ConfirmFn) => Promise<boolean>;
  setActiveTarget: (target: ModelTarget | null) => void;
  setProviders: (providers: ProviderProfile[]) => void;
  upsertProvider: (profile: ProviderProfile) => void;
  removeProvider: (id: string) => void;
  refreshProviders: () => Promise<void>;
  setSelectedModel: (id: string | null) => void;
  setComposing: (composing: boolean) => void;
  setVisionActive: (active: boolean) => void;
  setCommandOpen: (open: boolean) => void;
  editMessage: (id: string, content: string, confirm: ConfirmFn) => Promise<boolean>;
  setSettings: (settings: Settings) => void;
  setHardware: (hardware: HardwareReport | null) => void;
  setModelDownload: (progress: DownloadProgress | null) => void;
  setDownloadRequest: (request: DownloadRequest | null) => void;
  setDownloadPaused: (paused: boolean) => void;
  setEngineSpecs: (specs: EngineSpecView[]) => void;
  setEngineStatus: (status: EngineStatus) => void;
  setEngineProgress: (progress: InstallProgress | null) => void;
  setEngineCaps: (caps: EngineCapabilities | null) => void;
  setModels: (models: LocalModel[]) => void;
  setNotice: (notice: string | null) => void;
  dismissChatError: () => void;
}

function titleFrom(text: string): string {
  const single = text.replace(/\s+/g, " ").trim();
  return single.length > 48 ? `${single.slice(0, 47)}…` : single;
}

function isBlankAssistant(message: ChatMessage): boolean {
  return (
    message.role === "assistant" &&
    message.content.trim() === "" &&
    !message.reasoning &&
    (message.toolSteps?.length ?? 0) === 0
  );
}

function localTarget(model: LocalModel): ModelTarget {
  return {
    kind: "local",
    modelId: model.id,
    modelName: model.name,
    supportsVision: Boolean(model.mmprojPath),
  };
}

function summaryFor(
  conversationId: string,
  title: string,
  createdAtMs: number,
): ConversationSummary {
  const now = Date.now();
  return {
    id: conversationId,
    title,
    createdAtMs,
    updatedAtMs: now,
    messageCount: 2,
  };
}

export const useUi = create<UiState>((set, get) => {
  let stream: { id: string; controller: AbortController } | null = null;
  let workspaceRequest = 0;
  let providersRequest = 0;
  let preparingTarget = false;
  let awaitingPdfConsent = false;

  const settleTools = (streamId: string) => {
    set((state) => ({
      toolSteps: state.toolSteps.map((step) =>
        step.streamId === streamId && (step.status === "running" || step.status === "waiting")
          ? { ...step, status: "cancelled" }
          : step,
      ),
    }));
  };

  const updateTool = (event: ToolEvent, messageId: string) => {
    set((state) => {
      const position = state.toolSteps.findIndex(
        (step) => step.streamId === event.streamId && step.callId === event.callId,
      );
      const steps = [...state.toolSteps];
      const previous = steps[position] ?? {
        streamId: event.streamId,
        callId: event.callId,
        name: event.name,
        messageId,
      };
      const update =
        event.type === "toolCall" ? { status: "running" as const, arguments: event.arguments }
        : event.type === "toolApprovalRequired" ? { status: "waiting" as const, approval: event.approval }
        : { status: event.status, durationMs: event.durationMs, result: event.result, display: event.display };
      steps[position === -1 ? steps.length : position] = { ...previous, ...update };
      return { toolSteps: steps };
    });
  };

  const finishStream = (message: ChatMessage, ended: boolean) => {
    const state = get();
    set({
      messages: state.messages.map((item) =>
        item.id === state.streaming?.assistantId ? message : item,
      ),
      streaming: null,
    });
    if (ended) {
      void get().loadChats();
    }
  };

  const prepareTarget = async (target: ModelTarget, confirm: ConfirmFn) => {
    if (target.kind !== "local") return true;
    if (preparingTarget) return false;
    preparingTarget = true;
    try {
      const actual = await ipc.engineStatus().catch(() => null);
      if (actual) set({ engineStatus: actual });
      const engine = get().engineStatus;
      if (engine.modelId === target.modelId && engine.state === "ready") return true;
      const replacing = engine.state === "ready" && engine.modelId !== target.modelId;
      const started = await startModel(target.modelId, confirm, replacing ? async () => {
        set({ engineStatus: await ipc.engineStop() });
      } : undefined);
      if (!started) return false;
      set({ engineStatus: started });
      return started.state === "ready";
    } catch (cause) {
      set({ chatError: toAppError(cause), modelHintAt: Date.now() });
      return false;
    } finally {
      preparingTarget = false;
    }
  };

  const approvePdf = async (
    target: ModelTarget,
    turns: ReadonlyArray<Pick<ChatTurn, "attachments">>,
    confirm: ConfirmFn,
    approvedProviderId?: string | null,
  ): Promise<string | null | false> => {
    if (target.kind !== "provider" ||
        !turns.some((turn) => turn.attachments?.some((attachment) => attachment.kind === "pdf"))) {
      return null;
    }
    if (approvedProviderId === target.providerId) return approvedProviderId;
    if (awaitingPdfConsent) return false;
    awaitingPdfConsent = true;
    try {
      const accepted = await confirm({
        title: tr("chat.pdf.cloudTitle", { provider: target.providerName }),
        description: tr("chat.pdf.cloudDescription"),
        confirmLabel: tr("chat.send"),
        initialFocus: "cancel",
      });
      return accepted ? target.providerId : false;
    } finally {
      awaitingPdfConsent = false;
    }
  };

  const submit = async (
    turns: ChatTurn[],
    display: {
      userText: string;
      attachments: ChatAttachment[];
      createdAtMs: number;
      appendUser: boolean;
    },
    confirm: ConfirmFn,
    onAccepted?: () => void,
    approvedProviderId?: string | null,
  ): Promise<boolean> => {
    const state = get();
    const target = state.activeTarget;
    if (!target) {
      set({ modelHintAt: Date.now() });
      return false;
    }
    if (state.streaming) return false;
    const confirmPdfProviderId = await approvePdf(target, turns, confirm, approvedProviderId);
    if (confirmPdfProviderId === false || !(await prepareTarget(target, confirm))) return false;
    const current = get();
    if (current.streaming || current.activeChatId !== state.activeChatId || current.activeTarget !== target) {
      return false;
    }
    // PDF context validation can reject before the backend accepts the turn.
    // Keep the composer and its draft intact until the start event in that case.
    const deferComposer = Boolean(onAccepted && display.appendUser &&
      display.attachments.some((attachment) => attachment.kind === "pdf"));
    if (!deferComposer) onAccepted?.();
    const streamId = crypto.randomUUID();
    const assistantId = `local-assistant-${streamId}`;
    const userId = `local-user-${streamId}`;
    const skillIds = state.skillsByChat[state.activeChatId ?? ""] ?? [];
    const createdAtMs = display.createdAtMs;
    const optimisticUser: ChatMessage = {
      id: userId,
      conversationId: state.activeChatId ?? "",
      role: "user",
      content: display.userText,
      reasoning: null,
      modelLabel: null,
      providerId: null,
      ttftMs: null,
      tokPerSec: null,
      promptTokens: null,
      completionTokens: null,
      attachments: display.attachments,
      createdAtMs,
    };
    const optimisticAssistant: ChatMessage = {
      id: assistantId,
      conversationId: state.activeChatId ?? "",
      role: "assistant",
      content: "",
      reasoning: null,
      modelLabel:
        target.kind === "local"
          ? target.modelName
          : `${target.providerName} · ${target.modelName}`,
      providerId: target.kind === "provider" ? target.providerId : null,
      ttftMs: null,
      tokPerSec: null,
      promptTokens: null,
      completionTokens: null,
      attachments: [],
      createdAtMs: createdAtMs + 1,
    };

    const pendingMessages = (messages: ChatMessage[]) => [
      ...messages,
      ...(display.appendUser ? [optimisticUser] : []),
      optimisticAssistant,
    ];
    set((current) => ({
      messages: deferComposer ? current.messages : pendingMessages(current.messages),
      chatError: null,
      modelHintAt: 0,
      streaming: {
        streamId,
        assistantId,
        startedAtMs: performance.now(),
        firstTokenAtMs: null,
        chars: 0,
        tokPerSec: 0,
        reasoning: false,
      },
      metrics: { ...EMPTY_METRICS, samples: [] },
    }));

    const controller = new AbortController();
    stream = { id: streamId, controller };
    let lastSampleAt = 0;

    const handle = (event: ChatEvent) => {
      const active = get().streaming;
      // Delta and reasoning events carry no stream id, so this submit-scoped
      // check is the single guard that drops events from an aborted or
      // replaced stream.
      if (active?.streamId !== streamId) return;
      if (event.type === "toolCall" || event.type === "toolApprovalRequired" || event.type === "toolResult") {
        if (event.streamId === streamId) updateTool(event, active.assistantId);
        return;
      }
      if (event.type === "start") {
        if (deferComposer) onAccepted?.();
        set((current) => ({
          activeChatId: event.conversationId,
          skillsByChat:
            current.activeChatId === null &&
            (current.skillsByChat[""]?.length ?? 0) > 0
              ? (Object.fromEntries([
                  ...Object.entries(current.skillsByChat).filter(
                    ([key]) => key !== "",
                  ),
                  [event.conversationId, current.skillsByChat[""] ?? []],
                ]) as Record<string, string[]>)
              : current.skillsByChat,
          messages: (deferComposer ? pendingMessages(current.messages) : current.messages).map((message) =>
            message.id === userId
              ? { ...message, id: event.userMessageId, conversationId: event.conversationId }
              : message.id === assistantId
                ? {
                    ...message,
                    id: event.assistantMessageId,
                    conversationId: event.conversationId,
                  }
                : message,
          ),
          streaming: current.streaming
            ? { ...current.streaming, assistantId: event.assistantMessageId }
            : current.streaming,
          chats: current.chats.some((chat) => chat.id === event.conversationId)
            ? current.chats.map((chat) =>
                chat.id === event.conversationId
                  ? { ...chat, updatedAtMs: Date.now(), messageCount: chat.messageCount + 2 }
                  : chat,
              )
            : [
                summaryFor(
                  event.conversationId,
                  titleFrom(display.userText),
                  createdAtMs,
                ),
                ...current.chats,
              ],
        }));
        return;
      }
      if (event.type === "reasoning") {
        const active = get().streaming;
        if (!active) return;
        set((current) => ({
          streaming: current.streaming
            ? {
                ...current.streaming,
                firstTokenAtMs:
                  current.streaming.firstTokenAtMs ?? performance.now(),
                reasoning: true,
              }
            : current.streaming,
        }));
        set((current) => ({
          messages: current.messages.map((message) =>
            message.id === active.assistantId
              ? { ...message, reasoning: (message.reasoning ?? "") + event.delta }
              : message,
          ),
        }));
        return;
      }
      if (event.type === "delta") {
        const active = get().streaming;
        if (!active) return;
        const now = performance.now();
        const first = active.firstTokenAtMs ?? now;
        const chars = active.chars + event.delta.length;
        const elapsed = Math.max((now - first) / 1000, 0.001);
        const speed = chars / 4 / elapsed;
        const ttft = first - active.startedAtMs;
        const addSample = now - lastSampleAt > 280;
        if (addSample) lastSampleAt = now;
        set((current) => ({
          messages: current.messages.map((message) =>
            message.id === active.assistantId
              ? { ...message, content: message.content + event.delta }
              : message,
          ),
          streaming: current.streaming
            ? {
                ...current.streaming,
                firstTokenAtMs: current.streaming.firstTokenAtMs ?? now,
                chars,
                tokPerSec: speed,
              }
            : current.streaming,
          metrics: {
            ...current.metrics,
            ttftMs: Math.round(ttft),
            tokPerSec: speed,
            samples: addSample
              ? [...current.metrics.samples.slice(-39), speed]
              : current.metrics.samples,
          },
        }));
        return;
      }
      if (event.type === "usage") {
        set((current) => ({
          metrics: {
            ...current.metrics,
            promptTokens: event.promptTokens,
            completionTokens: event.completionTokens,
          },
        }));
        return;
      }
      if (event.type === "done" || event.type === "aborted") {
        const active = get().streaming;
        const message = event.message;
        finishStream(message, event.type === "done");
        set((current) => ({
          metrics: {
            ...current.metrics,
            ttftMs: event.ttftMs ?? current.metrics.ttftMs,
            tokPerSec: event.tokPerSec ?? current.metrics.tokPerSec,
            completionTokens:
              event.message.completionTokens ?? current.metrics.completionTokens,
            promptTokens: event.message.promptTokens ?? current.metrics.promptTokens,
            samples:
              event.tokPerSec != null
                ? [...current.metrics.samples.slice(-39), event.tokPerSec]
                : current.metrics.samples,
          },
          streaming: null,
          messages: current.messages.map((item) =>
            item.id === active?.assistantId || item.id === message.id
              ? message
              : item,
          ),
        }));
        return;
      }
      if (event.type === "error") {
        set((current) => {
          const messages = [...current.messages];
          const assistantIndex = messages.findIndex((message) => message.id === active.assistantId);
          const message = messages[assistantIndex];
          if (
            message &&
            isBlankAssistant(message) &&
            !current.toolSteps.some((step) => step.messageId === message.id)
          ) {
            messages.splice(assistantIndex, 1);
          }
          return {
            streaming: null,
            chatError: {
              code: event.code,
              message:
                event.code === "output_loop"
                  ? tr("errors.outputLoop")
                  : toAppError(event).message,
              retryable: event.retryable,
            },
            messages,
          };
        });
      }
    };

    try {
      await ipc.chatStream(
        {
          streamId,
          conversationId: get().activeChatId,
          target,
          messages: turns,
          confirmPdfProviderId,
          temperature: null,
          maxTokens: null,
          tools: { ...state.tools },
          skills: skillIds,
        },
        handle,
      );
      if (get().streaming?.streamId === streamId) {
        set({ streaming: null });
      }
      return true;
    } catch (cause) {
      const error = toAppError(cause);
      const active = get().streaming;
      if (active?.streamId !== streamId) return false;
      set((current) => ({
        streaming: null,
        chatError: {
          ...error,
          message:
            error.code === "output_loop"
              ? tr("errors.outputLoop")
              : error.message,
        },
        messages: current.messages.filter(
          (message) =>
            message.id !== active.assistantId ||
            current.toolSteps.some((step) => step.messageId === message.id),
        ),
      }));
      return false;
    } finally {
      settleTools(streamId);
      if (stream?.id === streamId) stream = null;
    }
  };

  return {
    view: "chat",
    sidebarOpen: true,
    telemetryOpen: false,
    tools: { web: false, files: false, terminal: false, mcp: false },
    skillsByChat: {},
    workspaceRoot: null,
    workspaceBusy: false,
    toolSteps: [],
    chats: [],
    activeChatId: null,
    messages: [],
    chatLoading: false,
    streaming: null,
    chatError: null,
    metrics: EMPTY_METRICS,
    activeTarget: null,
    providers: [],
    selectedModelId: null,
    modelHintAt: null,
    composing: false,
    visionActive: false,
    commandOpen: false,
    settings: DEFAULT_SETTINGS,
    hardware: null,
    engineSpecs: [],
    engineStatus: NOT_INSTALLED,
    engineProgress: null,
    modelDownload: null,
    downloadRequest: null,
    downloadPaused: false,
    engineCaps: null,
    models: [],
    notice: null,

    setView: (view) => set({ view }),
    toggleSidebar: () => set((s) => ({ sidebarOpen: !s.sidebarOpen })),
    toggleTelemetry: () => set((s) => ({ telemetryOpen: !s.telemetryOpen })),
    setTelemetryOpen: (open) => set({ telemetryOpen: open }),
    loadWorkspace: async () => {
      const request = ++workspaceRequest;
      try {
        const path = await ipc.workspaceGet();
        if (request === workspaceRequest && !get().workspaceBusy) {
          set({ workspaceRoot: path });
        }
      } catch (cause) {
        set({ notice: toAppError(cause).message });
      }
    },
    chooseWorkspace: async (clear = false) => {
      if (get().workspaceBusy || get().streaming) return false;
      set({ workspaceBusy: true });
      try {
        const path = clear ? null : await open({ directory: true, multiple: false });
        if (!clear && typeof path !== "string") return false;
        const workspaceRoot = await ipc.workspaceSet(path);
        set((state) => ({
          workspaceRoot,
          tools: workspaceRoot ? state.tools : { ...state.tools, files: false, terminal: false },
        }));
        return Boolean(workspaceRoot);
      } catch (cause) {
        set({ notice: toAppError(cause).message });
        return false;
      } finally {
        set({ workspaceBusy: false });
      }
    },
    toggleTool: async (tool) => {
      const before = get();
      if (!before.tools[tool] && (tool === "files" || tool === "terminal") && !before.workspaceRoot) {
        if (!(await before.chooseWorkspace())) return;
      }
      set((state) => ({ tools: { ...state.tools, [tool]: !state.tools[tool] } }));
    },
    setChatSkills: (ids) => {
      set((state) => ({
        skillsByChat: {
          ...state.skillsByChat,
          [state.activeChatId ?? ""]: ids,
        },
      }));
    },
    markEditRolledBack: (streamId, callId) => {
      set((state) => ({
        toolSteps: state.toolSteps.map((step) =>
          step.streamId === streamId && step.callId === callId ? { ...step, status: "rolledBack" } : step,
        ),
      }));
    },

    newChat: () => {
      const active = get().streaming;
      if (active) void ipc.chatAbort(active.streamId);
      set((state) => ({
        view: "chat",
        activeChatId: null,
        messages: [],
        composing: false,
        visionActive: false,
        streaming: null,
        chatError: null,
        skillsByChat: { ...state.skillsByChat, "": [] },
      }));
    },

    loadChats: async () => {
      try {
        set({ chats: await ipc.chatsList() });
      } catch {
        // Sidebar history stays empty when database access fails.
      }
    },

    openChat: async (id) => {
      const active = get().streaming;
      if (active) void ipc.chatAbort(active.streamId);
      set({ view: "chat", activeChatId: id, chatLoading: true, streaming: null });
      try {
        const detail = await ipc.chatGet(id);
        const target = get().activeTarget;
        const messages = detail.messages.filter(
          (message) => !isBlankAssistant(message),
        );
        const last = [...messages]
          .reverse()
          .find((message) => message.role === "assistant");
        const restoredSteps = messages.flatMap((message) =>
          ((message.toolSteps as ToolStep[] | undefined) ?? []).map((step) => ({
            ...step,
            streamId: "",
            messageId: message.id,
          })),
        );
        set({
          messages,
          toolSteps: restoredSteps,
          chatLoading: false,
          metrics: last
            ? {
                ...EMPTY_METRICS,
                ttftMs: last.ttftMs,
                tokPerSec: last.tokPerSec,
                promptTokens: last.promptTokens,
                completionTokens: last.completionTokens,
              }
            : EMPTY_METRICS,
          activeTarget: target,
        });
      } catch (cause) {
        set({ chatLoading: false, chatError: toAppError(cause) });
      }
    },

    deleteChat: async (id) => {
      await ipc.chatDelete(id);
      set((s) => ({
        chats: s.chats.filter((chat) => chat.id !== id),
        activeChatId: s.activeChatId === id ? null : s.activeChatId,
        messages: s.activeChatId === id ? [] : s.messages,
      }));
    },

    renameChat: async (id, title) => {
      await ipc.chatRename(id, title);
      set((s) => ({
        chats: s.chats.map((chat) =>
          chat.id === id ? { ...chat, title } : chat,
        ),
      }));
    },

    sendChat: async (text, attachments, confirm, onAccepted) => {
      const trimmed = text.trim();
      if (!trimmed && attachments.length === 0) return false;
      const target = get().activeTarget;
      if (!target) {
        set({ modelHintAt: Date.now() });
        return false;
      }
      const state = get();
      const turns: ChatTurn[] = state.messages
        .filter((message) => message.role !== "system")
        .map((message) => ({
          role: message.role,
          content: message.content,
          reasoning: message.reasoning,
          attachments: message.attachments,
        }));
      turns.push({ role: "user", content: trimmed, attachments });
      return submit(turns, {
        userText: trimmed,
        attachments,
        createdAtMs: Date.now(),
        appendUser: true,
      }, confirm, onAccepted);
    },

    abortChat: async () => {
      const active = get().streaming;
      if (!active) return;
      // Return the composer to Send immediately. Late deltas are rejected by
      // the stream guard above, and the partial answer stays visible.
      set({ streaming: null });
      settleTools(active.streamId);
      try {
        await ipc.chatAbort(active.streamId);
      } catch {
        // The stream is already detached locally; a failed IPC abort must not
        // keep the UI in a generating state.
      }
    },

    regenerate: async (confirm) => {
      const state = get();
      const target = state.activeTarget;
      if (!target || state.streaming) return false;
      const messages = [...state.messages];
      const turns: ChatTurn[] = messages.map((message) => ({
        role: message.role,
        content: message.content,
        reasoning: message.reasoning,
        attachments: message.attachments,
      }));
      const trailing = messages.at(-1);
      if (trailing?.role === "user") {
        // A failed attempt leaves the user turn without a reply. Retry that
        // turn instead of regenerating an older assistant message.
        if (!trailing.content.trim() && trailing.attachments.length === 0) return false;
        return submit(turns, {
          userText: trailing.content,
          attachments: trailing.attachments,
          createdAtMs: trailing.createdAtMs,
          appendUser: false,
        }, confirm);
      }
      let lastAssistant = -1;
      for (let index = messages.length - 1; index >= 0; index -= 1) {
        if (messages[index]?.role === "assistant") {
          lastAssistant = index;
          break;
        }
      }
      if (lastAssistant < 0) return false;
      const lastUser = [...messages.slice(0, lastAssistant)]
        .reverse()
        .find((message) => message.role === "user");
      if (!lastUser) return false;
      const kept = turns.slice(0, lastAssistant);
      return submit(kept, {
        userText: lastUser.content,
        attachments: lastUser.attachments,
        createdAtMs: lastUser.createdAtMs,
        appendUser: false,
      }, confirm, () => set({ messages: messages.slice(0, lastAssistant) }));
    },

    setActiveTarget: (activeTarget) =>
      set({
        activeTarget,
        selectedModelId:
          activeTarget?.kind === "local" ? activeTarget.modelId : null,
        modelHintAt: 0,
      }),
    setProviders: (providers) => set({ providers }),
    upsertProvider: (profile) => {
      providersRequest += 1;
      set((state) => ({
        providers: state.providers.some((item) => item.id === profile.id)
          ? state.providers.map((item) =>
              item.id === profile.id ? profile : item,
            )
          : [...state.providers, profile],
      }));
    },
    removeProvider: (id) => {
      providersRequest += 1;
      set((state) => ({
        providers: state.providers.filter((profile) => profile.id !== id),
      }));
    },
    refreshProviders: async () => {
      const request = ++providersRequest;
      try {
        const providers = await ipc.providersList();
        if (request === providersRequest) set({ providers });
      } catch {
        // Keep the last known profiles so a transient read error does not
        // clear the model picker.
      }
    },
    setSelectedModel: (id) => {
      const model = get().models.find((item) => item.id === id) ?? null;
      set({
        selectedModelId: id,
        activeTarget: model ? localTarget(model) : null,
        modelHintAt: 0,
      });
    },
    setComposing: (composing) => set({ composing }),
    setVisionActive: (visionActive) => set({ visionActive }),
    setCommandOpen: (commandOpen) => set({ commandOpen }),
    editMessage: async (id, content, confirm) => {
      const state = get();
      const conversationId = state.activeChatId;
      const target = state.activeTarget;
      if (!conversationId || !target || state.streaming) return false;
      const index = state.messages.findIndex((message) => message.id === id && message.role === "user");
      if (index < 0) return false;
      const approved = await approvePdf(target, state.messages.slice(0, index + 1), confirm);
      if (approved === false || !(await prepareTarget(target, confirm))) return false;
      const current = get();
      if (current.streaming || current.activeChatId !== conversationId || current.activeTarget !== target) {
        return false;
      }
      try {
        const detail = await ipc.chatEditMessage(conversationId, id, content);
        const edited = detail.messages.find((message) => message.id === id);
        if (!edited || edited.role !== "user" ||
            get().activeChatId !== conversationId || get().activeTarget !== target) return false;
        const turns: ChatTurn[] = detail.messages.map((message) => ({
          role: message.role,
          content: message.content,
          reasoning: message.reasoning,
          attachments: message.attachments,
        }));
        set({
          messages: detail.messages,
          metrics: { ...EMPTY_METRICS, samples: [] },
          chatError: null,
        });
        return submit(turns, {
          userText: edited.content,
          attachments: edited.attachments,
          createdAtMs: edited.createdAtMs,
          appendUser: false,
        }, confirm, undefined, approved);
      } catch (cause) {
        set({ chatError: toAppError(cause) });
        return false;
      }
    },
    setSettings: (settings) => set({ settings }),
    setHardware: (hardware) => set({ hardware }),
    setEngineSpecs: (engineSpecs) => set({ engineSpecs }),
    setEngineStatus: (engineStatus) => set({ engineStatus }),
    setEngineProgress: (engineProgress) => set({ engineProgress }),
    setModelDownload: (modelDownload) => set({ modelDownload }),
    setDownloadRequest: (downloadRequest) => set({ downloadRequest }),
    setDownloadPaused: (downloadPaused) => set({ downloadPaused }),
    setEngineCaps: (engineCaps) => set({ engineCaps }),
    setModels: (models) => {
      const current = get().activeTarget;
      set({ models });
      if (current?.kind === "local") {
        const model = models.find((item) => item.id === current.modelId);
        if (model) set({ activeTarget: localTarget(model) });
      }
    },
    setNotice: (notice) => set({ notice }),
    dismissChatError: () => set({ chatError: null }),
  };
});
