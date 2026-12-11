import { useConfirm } from "@/components/ConfirmProvider";
import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { AlertCircle, Check, Copy, FileText, Pencil, RefreshCw, X } from "lucide-react";
import { CompanionSlot } from "@/components/CompanionSlot";
import { useT } from "@/i18n";
import type { ChatMessage } from "@/ipc/contracts";
import { useUi, type ToolStep } from "@/store/ui";
import { Composer } from "./Composer";
import { PdfChip } from "./PdfChip";
import { EmptyState } from "./EmptyState";
import { Markdown } from "./Markdown";
import { ReasoningBlock } from "./ReasoningBlock";
import { ToolCard } from "./ToolCard";

const FLIGHT = { type: "spring" as const, stiffness: 260, damping: 28, mass: 0.9 };

function FlightCompanion({
  size,
  state,
  track,
  flight,
  sleeping,
}: {
  size: number;
  state: "idle" | "thinking" | "streaming" | "sleeping" | "vision" | "listening" | "tools" | "error";
  track?: boolean;
  flight?: boolean;
  sleeping?: boolean;
}) {
  const reduced = useReducedMotion();
  const slot = (
    <CompanionSlot
      size={size}
      state={state}
      track={track}
      className={sleeping ? "-mt-1.5" : undefined}
    />
  );
  if (!flight || reduced) return slot;
  return (
    <motion.div
      layoutId="toku-active-companion"
      transition={FLIGHT}
      className="shrink-0"
      data-toku-flight
    >
      {slot}
    </motion.div>
  );
}

function ThinkingDots() {
  const t = useT();
  return (
    <span className="inline-flex items-center gap-1 py-1" aria-label={t("chat.modelThinking")}>
      {[0, 1, 2].map((index) => (
        <motion.span
          key={index}
          animate={{ opacity: [0.25, 1, 0.25] }}
          transition={{ duration: 1.1, repeat: Infinity, delay: index * 0.16 }}
          className="h-1 w-1 rounded-full bg-ink-3"
        />
      ))}
    </span>
  );
}

function MessageActions({
  content,
  onRegenerate,
}: {
  content: string;
  onRegenerate: () => void;
}) {
  const [copied, setCopied] = useState(false);
  const t = useT();
  return (
    <div className="mt-1.5 flex items-center gap-3">
      <button
        type="button"
        onClick={async () => {
          await navigator.clipboard.writeText(content);
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1400);
        }}
        className="flex items-center gap-1 text-[10.5px] text-ink-3 transition-colors hover:text-ink"
      >
        {copied ? <Check size={11} /> : <Copy size={11} />}
        {copied ? t("common.copied") : t("common.copy")}
      </button>
      <button
        type="button"
        onClick={onRegenerate}
        className="flex items-center gap-1 text-[10.5px] text-ink-3 transition-colors hover:text-ink"
      >
        <RefreshCw size={11} />
        {t("chat.regenerate")}
      </button>
    </div>
  );
}

function stripToolMarkup(text: string): string {
  let output = text;
  for (;;) {
    const start = output.indexOf("<tool_call>");
    if (start < 0) {
      return output;
    }
    const end = output.indexOf("</tool_call>", start);
    const before = output.slice(0, start);
    output = end < 0 ? before : before + output.slice(end + "</tool_call>".length);
  }
}

function AssistantRow({
  message,
  last,
  streaming,
  steps,
  onRegenerate,
}: {
  message: ChatMessage;
  last: boolean;
  streaming: boolean;
  steps: ToolStep[];
  onRegenerate: () => void;
}) {
  const live = useUi((state) =>
    state.streaming?.assistantId === message.id ? state.streaming : null,
  );
  const t = useT();
  const toolStatus = steps.at(-1)?.status;
  const chatState = live
    ? message.content
      ? "streaming"
      : "thinking"
    : last
      ? "idle"
      : "sleeping";
  const state = live && toolStatus === "running" ? "tools"
    : live && toolStatus === "waiting" ? "idle"
    : last && toolStatus === "error" ? "error"
    : chatState;
  const ttft = live?.firstTokenAtMs
    ? live.firstTokenAtMs - live.startedAtMs
    : message.ttftMs;
  const tokPerSec = live?.tokPerSec || message.tokPerSec;

  return (
    <div className="flex items-start gap-3" data-assistant-row>
      <FlightCompanion
        size={36}
        state={state}
        flight={streaming && steps.length === 0}
        track={!streaming}
        sleeping={!last && !streaming}
      />
      <div className="min-w-0 flex-1">
        {message.reasoning ? (
          <ReasoningBlock
            text={message.reasoning}
            streaming={Boolean(live)}
            startedAtMs={live?.startedAtMs}
            durationMs={null}
          />
        ) : null}
        {steps.length ? (
          <div className="mb-2 space-y-1.5" aria-label={t("chat.toolSteps")}>
            {steps.map((step) => <ToolCard key={`${step.streamId}:${step.callId}`} step={step} />)}
          </div>
        ) : null}
        {stripToolMarkup(message.content) ? (
          <Markdown content={stripToolMarkup(message.content)} />
        ) : live && toolStatus !== "waiting" && toolStatus !== "running" ? (
          <ThinkingDots />
        ) : null}
        {!streaming && (tokPerSec || ttft) ? (
          <div className="mt-2 font-mono text-[10px] text-ink-3">
            {tokPerSec ? `${tokPerSec.toFixed(1)} ${t("common.tokensPerSecond")}` : null}
            {tokPerSec && ttft ? " · " : null}
            {ttft ? t("chat.ttft", { ms: Math.round(ttft) }) : null}
            {message.completionTokens
              ? ` · ${message.completionTokens} ${t("common.tokensShort")}`
              : null}
          </div>
        ) : null}
        {last && !streaming && message.content ? (
          <MessageActions content={message.content} onRegenerate={onRegenerate} />
        ) : null}
      </div>
    </div>
  );
}

function UserRow({
  message,
  disabled,
  onEdit,
}: {
  message: ChatMessage;
  disabled: boolean;
  onEdit: (id: string, content: string) => Promise<boolean>;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(message.content);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const t = useT();

  const save = async () => {
    const value = draft.trim();
    if (!value || busy) return;
    if (value === message.content) {
      setEditing(false);
      return;
    }
    setBusy(true);
    const ok = await onEdit(message.id, value);
    setBusy(false);
    if (ok) setEditing(false);
  };

  return (
    <div className="group flex justify-end" data-user-row>
      <div className="max-w-[85%]">
        <div className="rounded-md border border-line bg-surface-2 px-3 py-2">
          {message.attachments.length > 0 ? (
            <div className="mb-2 flex flex-wrap gap-1.5">
              {message.attachments.map((attachment) =>
                attachment.kind === "image" ? (
                  <img
                    key={attachment.id}
                    src={`data:${attachment.mime};base64,${attachment.dataBase64}`}
                    alt={attachment.name}
                    className="h-16 w-16 rounded border border-line object-cover"
                  />
                ) : attachment.kind === "pdf" ? (
                  <PdfChip key={attachment.id} attachment={attachment} />
                ) : (
                  <span
                    key={attachment.id}
                    data-text-attachment
                    className="flex h-7 max-w-[240px] items-center gap-1.5 rounded border border-line bg-surface-1 px-2 text-[10.5px] text-ink-2"
                  >
                    <FileText size={11} className="shrink-0 text-ink-3" />
                    <span className="truncate">{attachment.name}</span>
                  </span>
                ),
              )}
            </div>
          ) : null}
          {editing ? (
            <div className="w-[min(560px,70vw)]" data-edit-message-editor>
              <textarea
                value={draft}
                rows={Math.min(8, Math.max(2, draft.split("\n").length))}
                autoFocus
                aria-label={t("chat.editMessage")}
                onChange={(event) => setDraft(event.target.value)}
                className="block w-full resize-y rounded border border-line bg-surface-1 px-2 py-1.5 text-[13px] leading-relaxed text-ink focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
              />
              <div className="mt-1.5 flex justify-end gap-1.5">
                <button
                  type="button"
                  onClick={() => {
                    setDraft(message.content);
                    setEditing(false);
                  }}
                  className="h-6 rounded px-2 text-[10.5px] text-ink-3 hover:bg-surface-3 hover:text-ink"
                >
                  {t("common.cancel")}
                </button>
                <button
                  type="button"
                  data-edit-submit
                  disabled={busy || !draft.trim()}
                  onClick={() => void save()}
                  className="h-6 rounded bg-accent px-2.5 text-[10.5px] text-white hover:bg-accent-hover disabled:opacity-50"
                >
                  {busy ? t("chat.sending") : t("chat.send")}
                </button>
              </div>
            </div>
          ) : (
            <div className="whitespace-pre-wrap text-[13px] leading-relaxed text-ink">
              {message.content}
            </div>
          )}
        </div>
        {!editing ? (
          <div className="mt-1 flex justify-end gap-3 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
            <button
              type="button"
              data-user-copy
              onClick={async () => {
                await navigator.clipboard.writeText(message.content);
                setCopied(true);
                window.setTimeout(() => setCopied(false), 1400);
              }}
              className="flex items-center gap-1 text-[10.5px] text-ink-3 hover:text-ink"
            >
              {copied ? <Check size={11} /> : <Copy size={11} />}
              {copied ? t("common.copied") : t("common.copy")}
            </button>
            <button
              type="button"
              data-user-edit
              disabled={disabled}
              onClick={() => {
                setDraft(message.content);
                setEditing(true);
              }}
              className="flex items-center gap-1 text-[10.5px] text-ink-3 hover:text-ink disabled:opacity-40"
            >
              <Pencil size={11} />
              {t("common.edit")}
            </button>
          </div>
        ) : null}
      </div>
    </div>
  );
}

export function ChatView() {
  const messages = useUi((s) => s.messages);
  const streaming = useUi((s) => s.streaming);
  const steps = useUi((s) => s.toolSteps);
  const chatError = useUi((s) => s.chatError);
  const confirm = useConfirm();
  const regenerate = useUi((s) => s.regenerate);
  const editMessage = useUi((s) => s.editMessage);
  const dismissChatError = useUi((s) => s.dismissChatError);
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const countRef = useRef(0);
  const dragDepth = useRef(0);
  const [dragging, setDragging] = useState(false);
  const t = useT();

  useEffect(() => {
    const hasFiles = (event: DragEvent) => Array.from(event.dataTransfer?.types ?? []).includes("Files");
    const enter = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      dragDepth.current += 1;
      setDragging(true);
    };
    const over = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
    };
    const leave = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      dragDepth.current = Math.max(0, dragDepth.current - 1);
      if (dragDepth.current === 0) setDragging(false);
    };
    const drop = (event: DragEvent) => {
      event.preventDefault();
      dragDepth.current = 0;
      setDragging(false);
      const files = Array.from(event.dataTransfer?.files ?? []);
      if (files.length > 0) {
        window.dispatchEvent(new CustomEvent("toku:attach-files", { detail: files }));
      }
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, []);

  useEffect(() => {
    const grew = messages.length > countRef.current;
    countRef.current = messages.length;
    // A new message always wins: jump to it even if the user had scrolled up.
    if (grew) stickRef.current = true;
    if (!stickRef.current) return;
    const node = scrollRef.current;
    if (!node) return;
    node.scrollTo({
      top: node.scrollHeight,
      behavior: grew ? "auto" : "smooth",
    });
  }, [messages, steps, streaming?.chars]);

  const lastAssistantId = [...messages]
    .reverse()
    .find((message) => message.role === "assistant")?.id;
  const streamSteps = steps.filter((step) => step.streamId === streaming?.streamId);
  const streamLabel = streamSteps.some((step) => step.status === "waiting") ? t("chat.awaitingApproval")
    : streamSteps.some((step) => step.status === "running") ? t("chat.runningTool")
    : streaming?.reasoning ? t("chat.reasoning") : t("chat.typing");

  return (
    <div className="flex h-full min-h-0 flex-col">
      {messages.length === 0 ? (
        <div className="flex min-h-0 flex-1 flex-col justify-center px-6 pb-12">
          <div className="mx-auto w-full max-w-[760px]">
            <EmptyState />
            <div className="mt-7">
              <Composer />
            </div>
          </div>
        </div>
      ) : (
        <>
          <div
            ref={scrollRef}
            onScroll={(event) => {
              const node = event.currentTarget;
              stickRef.current = node.scrollHeight - node.scrollTop - node.clientHeight < 90;
            }}
            className="min-h-0 flex-1 overflow-y-auto px-6 py-6"
          >
            <div className="mx-auto max-w-[760px] space-y-5">
              {messages.map((message) =>
                message.role === "assistant" ? (
                  <AssistantRow
                    key={message.id}
                    message={message}
                    last={message.id === lastAssistantId}
                    streaming={streaming?.assistantId === message.id}
                    steps={steps.filter((step) => step.messageId === message.id)}
                    onRegenerate={() => regenerate(confirm)}
                  />
                ) : (
                  <UserRow
                    key={message.id}
                    message={message}
                    disabled={Boolean(streaming)}
                    onEdit={(id, content) => editMessage(id, content, confirm)}
                  />
                ),
              )}
            </div>
          </div>

          {chatError ? (
            <div className="mx-auto w-full max-w-[760px] px-6">
              <div
                role="alert"
                className="mb-2 flex items-start gap-2 rounded-md border border-[#DC2626]/30 bg-[#DC2626]/5 px-3 py-2 text-[11.5px] text-[#F87171]"
              >
                <AlertCircle size={13} className="mt-0.5 shrink-0" />
                <span className="min-w-0 flex-1">{chatError.message}</span>
                <button
                  type="button"
                  onClick={dismissChatError}
                  aria-label={t("chat.dismissError")}
                  className="shrink-0 text-ink-3 hover:text-ink"
                >
                  <X size={12} />
                </button>
              </div>
            </div>
          ) : null}

          <div className="shrink-0 px-6 pb-5">
            <div className="mx-auto max-w-[760px]">
              {streaming ? (
                <div className="mb-2 px-0.5">
                  <span role="status" className="text-[10.5px] text-ink-3">
                    {streamLabel}
                  </span>
                </div>
              ) : null}
              <Composer />
            </div>
          </div>
        </>
      )}
      <span className="sr-only" aria-live="polite">
        {streaming ? t("chat.generatingResponse") : ""}
      </span>
      {dragging ? (
        <div
          className="pointer-events-none fixed inset-0 z-40 flex items-center justify-center bg-black/65 px-6"
          data-drop-overlay
        >
          <div className="rounded-lg border border-line-strong bg-surface-1 px-6 py-4 text-center shadow-2xl">
            <div className="text-[13px] font-medium text-ink">
              {t("chat.dropToAttach")}
            </div>
            <div className="mt-1 text-[11px] text-ink-3">
              {t("chat.dropFormats")}
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
