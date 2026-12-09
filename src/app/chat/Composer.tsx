import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  ArrowUp,
  FileText,
  Folder,
  FolderTree,
  Globe2,
  ImagePlus,
  Plug,
  Square,
  SquareTerminal,
  X,
} from "lucide-react";
import type { ChatAttachment } from "@/ipc/contracts";
import { tr, useT } from "@/i18n";
import type { ChatKey } from "@/i18n/chat";
import { cn } from "@/lib/cn";
import { snap } from "@/lib/motion";
import { useUi, type ToolId } from "@/store/ui";

const TOOLS: Array<{
  id: ToolId;
  labelKey: ChatKey;
  icon: React.ComponentType<{ size?: number; strokeWidth?: number }>;
}> = [
  { id: "web", labelKey: "chat.tool.web", icon: Globe2 },
  { id: "files", labelKey: "chat.tool.files", icon: FolderTree },
  { id: "terminal", labelKey: "chat.tool.terminal", icon: SquareTerminal },
  { id: "mcp", labelKey: "chat.tool.mcp", icon: Plug },
];

const MAX_IMAGES = 4;
const MAX_TEXT = 6;
const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
const MAX_TEXT_BYTES = 256 * 1024;
const TEXT_EXTENSIONS = /\.(txt|md|markdown|json|jsonl|csv|tsv|log|xml|ya?ml|toml|ini|cfg|conf|ts|tsx|js|jsx|mjs|cjs|css|scss|html|rs|py|go|java|c|h|cpp|hpp|sh|ps1|sql)$/i;

function shortName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

function readImage(file: File): Promise<ChatAttachment> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(tr("chat.readImageFailed")));
    reader.onload = () => {
      const result = String(reader.result ?? "");
      const comma = result.indexOf(",");
      if (comma < 0) {
        reject(new Error(tr("chat.readImageFailed")));
        return;
      }
      resolve({
        id: crypto.randomUUID(),
        kind: "image",
        mime: file.type || "image/png",
        name: file.name,
        dataBase64: result.slice(comma + 1),
      });
    };
    reader.readAsDataURL(file);
  });
}

function readText(file: File): Promise<ChatAttachment> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(tr("chat.readTextFailed", { name: file.name })));
    reader.onload = () => {
      resolve({
        id: crypto.randomUUID(),
        kind: "text",
        mime: file.type || "text/plain",
        name: file.name,
        text: String(reader.result ?? ""),
      });
    };
    reader.readAsText(file);
  });
}

function isImage(file: File): boolean {
  return file.type.startsWith("image/");
}

function isTextFile(file: File): boolean {
  return (
    file.type.startsWith("text/") ||
    ["application/json", "application/xml"].includes(file.type) ||
    TEXT_EXTENSIONS.test(file.name)
  );
}

export function Composer() {
  const [draft, setDraft] = useState("");
  const [attachments, setAttachments] = useState<ChatAttachment[]>([]);
  const [attachError, setAttachError] = useState<string | null>(null);
  const [hintVisible, setHintVisible] = useState(false);
  const tools = useUi((s) => s.tools);
  const toggleTool = useUi((s) => s.toggleTool);
  const workspaceRoot = useUi((s) => s.workspaceRoot);
  const chooseWorkspace = useUi((s) => s.chooseWorkspace);
  const workspaceBusy = useUi((s) => s.workspaceBusy);
  const sendChat = useUi((s) => s.sendChat);
  const abortChat = useUi((s) => s.abortChat);
  const streaming = useUi((s) => s.streaming);
  const activeTarget = useUi((s) => s.activeTarget);
  const setComposing = useUi((s) => s.setComposing);
  const setVisionActive = useUi((s) => s.setVisionActive);
  const hintAt = useUi((s) => s.modelHintAt);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const supportsVision = activeTarget?.supportsVision ?? false;
  const images = attachments.filter((item) => item.kind === "image");
  const visionBlocked = images.length > 0 && !supportsVision;
  const t = useT();

  useEffect(() => {
    textareaRef.current?.focus();
  }, []);

  useEffect(
    () => () => {
      setComposing(false);
      setVisionActive(false);
    },
    [setComposing, setVisionActive],
  );

  useEffect(() => {
    setVisionActive(images.length > 0);
  }, [images.length, setVisionActive]);

  useEffect(() => {
    if (!hintAt) {
      setHintVisible(false);
      return;
    }
    setHintVisible(true);
    const timer = window.setTimeout(() => setHintVisible(false), 3200);
    return () => window.clearTimeout(timer);
  }, [hintAt]);

  useEffect(() => {
    const node = textareaRef.current;
    if (!node) return;
    node.style.height = "0px";
    node.style.height = `${Math.min(node.scrollHeight, 180)}px`;
  }, [draft]);

  const addFiles = async (files: File[]) => {
    const candidates = files.filter((file) => isImage(file) || isTextFile(file));
    if (candidates.length === 0) {
      setAttachError(t("chat.attachHint"));
      return;
    }
    setAttachError(null);
    let nextImages = images.length;
    let nextText = attachments.length - images.length;
    const next: ChatAttachment[] = [];
    for (const file of candidates) {
      if (isImage(file)) {
        if (nextImages >= MAX_IMAGES) {
          setAttachError(t("chat.attachMaxImages", { n: MAX_IMAGES }));
          continue;
        }
        if (file.size > MAX_IMAGE_BYTES) {
          setAttachError(t("chat.imageTooLarge", { name: file.name }));
          continue;
        }
        try {
          next.push(await readImage(file));
          nextImages += 1;
        } catch (error) {
          setAttachError(error instanceof Error ? error.message : t("chat.readFileFailed"));
        }
        continue;
      }
      if (nextText >= MAX_TEXT) {
        setAttachError(t("chat.attachMaxText", { n: MAX_TEXT }));
        continue;
      }
      if (file.size > MAX_TEXT_BYTES) {
        setAttachError(t("chat.textTooLarge", { name: file.name }));
        continue;
      }
      try {
        next.push(await readText(file));
        nextText += 1;
      } catch (error) {
        setAttachError(error instanceof Error ? error.message : t("chat.readFileFailed"));
      }
    }
    if (next.length > 0) {
      setAttachments((current) => [...current, ...next]);
    }
  };

  useEffect(() => {
    const receive = (event: Event) => {
      const files = (event as CustomEvent<File[]>).detail;
      if (Array.isArray(files) && files.length > 0) void addFiles(files);
    };
    window.addEventListener("toku:attach-files", receive);
    return () => window.removeEventListener("toku:attach-files", receive);
  }, [attachments, images.length]);

  const submit = () => {
    if (streaming) return;
    const text = draft.trim();
    if (!text && attachments.length === 0) return;
    if (visionBlocked) {
      setAttachError(t("chat.visionRequired"));
      return;
    }
    if (!activeTarget) {
      void sendChat(text, attachments);
      return;
    }
    setDraft("");
    setComposing(false);
    setAttachError(null);
    void sendChat(text, attachments);
    setAttachments([]);
  };

  return (
    <div className="w-full">
      <div className="rounded-lg border border-line bg-surface-2 transition-[border-color,box-shadow] duration-150 focus-within:border-line-strong focus-within:ring-1 focus-within:ring-accent/35">
        {attachments.length > 0 ? (
          <div className="flex flex-wrap gap-1.5 px-3 pt-2.5">
            {attachments.map((attachment) => (
              <div key={attachment.id} className="relative">
                {attachment.kind === "image" ? (
                  <img
                    src={`data:${attachment.mime};base64,${attachment.dataBase64}`}
                    alt={attachment.name}
                    className="h-12 w-12 rounded border border-line object-cover"
                  />
                ) : (
                  <span className="flex h-7 max-w-[220px] items-center gap-1.5 rounded border border-line bg-surface-1 pl-2 pr-1.5 text-[10.5px] text-ink-2">
                    <FileText size={11} className="shrink-0 text-ink-3" />
                    <span className="truncate">{attachment.name}</span>
                  </span>
                )}
                <button
                  type="button"
                  aria-label={t("chat.removeAttachment", { name: attachment.name })}
                  onClick={() =>
                    setAttachments((current) =>
                      current.filter((item) => item.id !== attachment.id),
                    )
                  }
                  className={cn(
                    "grid h-4 w-4 place-items-center rounded-full border border-line bg-surface-3 text-ink-2 hover:text-ink",
                    attachment.kind === "text"
                      ? "ml-0.5"
                      : "absolute -right-1 -top-1",
                  )}
                >
                  <X size={9} />
                </button>
              </div>
            ))}
          </div>
        ) : null}

        {visionBlocked ? (
          <p className="px-3 pt-2 text-[10.5px] leading-snug text-[#FBBF24]">
            {t("chat.noVision")}
          </p>
        ) : null}

        <textarea
          ref={textareaRef}
          data-composer-input
          rows={1}
          value={draft}
          onChange={(event) => {
            const value = event.target.value;
            setDraft(value);
            setComposing(value.trim().length > 0);
          }}
          onPaste={(event) => {
            const files = Array.from(event.clipboardData.files);
            if (files.some((file) => isImage(file) || isTextFile(file))) {
              event.preventDefault();
              void addFiles(files);
            }
          }}
          onFocus={() => {
            if (draft.trim()) setComposing(true);
          }}
          onBlur={() => setComposing(false)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              submit();
            }
          }}
          placeholder={t("chat.placeholder")}
          aria-label={t("chat.messageInput")}
          className="block max-h-[180px] w-full resize-none bg-transparent px-3 pb-1 pt-2.5 text-[13px] leading-relaxed text-ink placeholder:text-ink-3 focus:outline-none"
        />

        <div className="flex items-center justify-between gap-2 px-2 pb-2">
          <div className="flex min-w-0 items-center gap-0.5">
            {TOOLS.map(({ id, labelKey, icon: Icon }) => {
              const active = tools[id];
              return (
                <motion.button
                  key={id}
                  type="button"
                  onClick={() => void toggleTool(id)}
                  disabled={Boolean(streaming) || workspaceBusy}
                  data-chat-tool={id}
                  whileTap={{ scale: 0.98 }}
                  transition={snap}
                  aria-pressed={active}
                  className={cn(
                    "flex h-6 items-center gap-1.5 rounded px-2 text-[11px] transition-colors disabled:opacity-60",
                    active
                      ? "bg-accent/15 text-accent-hover ring-1 ring-inset ring-accent/30"
                      : "text-ink-3 hover:bg-surface-3 hover:text-ink-2",
                  )}
                >
                  <Icon size={12} strokeWidth={1.8} />
                  <span>{t(labelKey)}</span>
                </motion.button>
              );
            })}
            {workspaceRoot ? (
              <span
                data-workspace-chip
                className="ml-1 flex h-6 min-w-0 items-center gap-1 rounded border border-line bg-surface-1 pl-1.5 pr-0.5 text-[10.5px] text-ink-2"
              >
                <Folder size={11} className="shrink-0 text-ink-3" />
                <span className="max-w-[110px] truncate">{shortName(workspaceRoot)}</span>
                <button
                  type="button"
                  aria-label={t("chat.resetWorkspace")}
                  title={t("chat.resetWorkspace")}
                  disabled={Boolean(streaming) || workspaceBusy}
                  onClick={() => void chooseWorkspace(true)}
                  className="grid h-5 w-5 place-items-center rounded text-ink-3 hover:bg-surface-3 hover:text-ink disabled:opacity-50"
                >
                  <X size={9} />
                </button>
              </span>
            ) : null}
            <span className="mx-1 h-3 w-px bg-line" />
            <button
              type="button"
              onClick={(event) => {
                event.preventDefault();
                event.stopPropagation();
                const input = fileRef.current;
                if (!input) return;
                input.value = "";
                input.click();
              }}
              title={t("chat.attachFileTitle")}
              aria-label={t("chat.attachFile")}
              className="grid h-6 w-6 place-items-center rounded text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
            >
              <ImagePlus size={13} strokeWidth={1.8} />
            </button>
            <input
              ref={fileRef}
              type="file"
              accept="image/png,image/jpeg,image/webp,text/*,.md,.json,.csv,.txt,.log,.xml,.yaml,.yml,.toml,.ts,.tsx,.js,.jsx,.rs,.py,.go,.java,.c,.h,.cpp,.hpp,.sh,.ps1,.sql"
              multiple
              data-composer-file
              className="hidden"
              onChange={(event) => {
                void addFiles(Array.from(event.target.files ?? []));
                event.target.value = "";
              }}
            />
          </div>

          <div className="flex shrink-0 items-center gap-2">
            <span className="hidden font-mono text-[10px] text-ink-3 min-[900px]:block">
              ⏎
            </span>
            {streaming ? (
              <motion.button
                type="button"
                onClick={() => void abortChat()}
                whileTap={{ scale: 0.96 }}
                transition={snap}
                aria-label={t("chat.stopGenerating")}
                title={t("chat.stopGenerating")}
                className="grid h-6 w-6 place-items-center rounded border border-line bg-surface-3 text-ink transition-colors hover:border-line-strong"
              >
                <Square size={9} fill="currentColor" />
              </motion.button>
            ) : (
              <motion.button
                type="button"
                onClick={submit}
                whileTap={{ scale: 0.96 }}
                transition={snap}
                aria-label={t("chat.send")}
                title={t("chat.send")}
                className="grid h-6 w-6 place-items-center rounded bg-accent text-white transition-colors hover:bg-accent-hover"
              >
                <ArrowUp size={13} strokeWidth={2} />
              </motion.button>
            )}
          </div>
        </div>
      </div>

      <AnimatePresence>
        {attachError ? (
          <motion.p
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.14 }}
            role="status"
            className="mt-2 text-[11px] text-[#F87171]"
          >
            {attachError}
          </motion.p>
        ) : null}
        {hintVisible ? (
          <motion.p
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.14 }}
            role="status"
            className="mt-2 text-[11px] text-ink-3"
          >
            {t("chat.selectModelToSend")}
          </motion.p>
        ) : null}
      </AnimatePresence>
    </div>
  );
}
