import { useConfirm } from "@/components/ConfirmProvider";
import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  ArrowUp,
  FileText,
  Folder,
  FolderTree,
  Globe2,
  ImagePlus,
  Plug,
  Search,
  Sparkles,
  Square,
  SquareTerminal,
  X,
} from "lucide-react";
import type { ChatAttachment, SkillView } from "@/ipc/contracts";
import { PdfChip } from "./PdfChip";
import { ipc, isTauri, toAppError } from "@/ipc/client";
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
const MAX_PDF_BYTES = 25 * 1024 * 1024;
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

function isPdf(file: File): boolean {
  return file.type === "application/pdf" || /\.pdf$/i.test(file.name);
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
  const [readingFiles, setReadingFiles] = useState(false);
  const readingRef = useRef(false);
  const [attachError, setAttachError] = useState<string | null>(null);
  const [hintVisible, setHintVisible] = useState(false);
  const [skillsOpen, setSkillsOpen] = useState(false);
  const [skillQuery, setSkillQuery] = useState("");
  const [availableSkills, setAvailableSkills] = useState<SkillView[]>([]);
  const [skillsLoading, setSkillsLoading] = useState(false);
  const [skillsError, setSkillsError] = useState<string | null>(null);
  const tools = useUi((s) => s.tools);
  const toggleTool = useUi((s) => s.toggleTool);
  const skillsByChat = useUi((s) => s.skillsByChat);
  const setChatSkills = useUi((s) => s.setChatSkills);
  const activeChatId = useUi((s) => s.activeChatId);
  const ctxLimit = useUi((s) => s.settings.ctxLimit);
  const workspaceRoot = useUi((s) => s.workspaceRoot);
  const chooseWorkspace = useUi((s) => s.chooseWorkspace);
  const workspaceBusy = useUi((s) => s.workspaceBusy);
  const confirm = useConfirm();
  const sendChat = useUi((s) => s.sendChat);
  const abortChat = useUi((s) => s.abortChat);
  const streaming = useUi((s) => s.streaming);
  const activeTarget = useUi((s) => s.activeTarget);
  const setComposing = useUi((s) => s.setComposing);
  const setVisionActive = useUi((s) => s.setVisionActive);
  const hintAt = useUi((s) => s.modelHintAt);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const skillsRef = useRef<HTMLDivElement>(null);
  const activeSkills = skillsByChat[activeChatId ?? ""] ?? [];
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

  useEffect(() => {
    if (streaming) setSkillsOpen(false);
  }, [streaming]);

  useEffect(() => {
    if (!skillsOpen) return;
    let alive = true;
    setSkillsLoading(true);
    ipc
      .skillsList()
      .then((list) => {
        if (!alive) return;
        setAvailableSkills(list);
        setSkillsError(null);
      })
      .catch((cause) => {
        if (alive) setSkillsError(toAppError(cause).message);
      })
      .finally(() => {
        if (alive) setSkillsLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [skillsOpen]);

  useEffect(() => {
    if (!skillsOpen) return;
    const onPointer = (event: PointerEvent) => {
      if (!skillsRef.current?.contains(event.target as Node)) {
        setSkillsOpen(false);
      }
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSkillsOpen(false);
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [skillsOpen]);

  useEffect(() => {
    if (!skillsOpen) setSkillQuery("");
  }, [skillsOpen]);

  const filteredSkills = useMemo(() => {
    const query = skillQuery.trim().toLowerCase();
    if (!query) return availableSkills;
    return availableSkills.filter(
      (skill) =>
        skill.name.toLowerCase().includes(query) ||
        skill.description.toLowerCase().includes(query),
    );
  }, [availableSkills, skillQuery]);

  const activeSkillTokens = useMemo(
    () =>
      availableSkills
        .filter((skill) => activeSkills.includes(skill.id))
        .reduce((total, skill) => total + skill.tokens, 0),
    [activeSkills, availableSkills],
  );
  const contextWindow = ctxLimit ?? 4096;
  const contextPercent =
    contextWindow > 0 ? Math.round((activeSkillTokens / contextWindow) * 100) : 0;

  const toggleSkill = (id: string) => {
    setChatSkills(
      activeSkills.includes(id)
        ? activeSkills.filter((skillId) => skillId !== id)
        : [...activeSkills, id],
    );
  };

  const openSkillsSettings = () => {
    setSkillsOpen(false);
    const target = window as Window & { __tokuOpenSkills?: boolean };
    target.__tokuOpenSkills = true;
    window.dispatchEvent(new CustomEvent("toku:open-skills"));
    useUi.setState({ view: "settings" });
  };

  const addFiles = async (files: File[]) => {
    if (readingRef.current) return;
    const candidates = files.filter((file) => isPdf(file) || isImage(file) || isTextFile(file));
    if (candidates.length === 0) {
      setAttachError(t("chat.attachHint"));
      return;
    }
    const next: ChatAttachment[] = [];
    let nextImages = images.length;
    let nextText = attachments.length - images.length;
    let notice: string | null = null;
    readingRef.current = true;
    setReadingFiles(true);
    setAttachError(null);
    try {
      for (const file of candidates) {
        const pdf = isPdf(file);
        const image = !pdf && isImage(file);
        if (image && nextImages >= MAX_IMAGES) {
          notice = t("chat.attachMaxImages", { n: MAX_IMAGES });
          continue;
        }
        if (!image && nextText >= MAX_TEXT) {
          notice = t("chat.attachMaxText", { n: MAX_TEXT });
          continue;
        }
        if (file.size > (pdf ? MAX_PDF_BYTES : image ? MAX_IMAGE_BYTES : MAX_TEXT_BYTES)) {
          notice = pdf ? t("errors.pdfTooLarge") : t(image ? "chat.imageTooLarge" : "chat.textTooLarge", { name: file.name });
          continue;
        }
        try {
          if (pdf) {
            if (!isTauri()) {
              notice = t("errors.desktopOnly");
              continue;
            }
            const result = await ipc.pdfExtract(await file.arrayBuffer());
            next.push({ ...result, id: crypto.randomUUID(), kind: "pdf", name: file.name });
            if (result.truncated) notice = t("chat.pdf.truncated");
          } else {
            next.push(await (image ? readImage(file) : readText(file)));
          }
          if (image) nextImages += 1;
          else nextText += 1;
        } catch (error) {
          notice = pdf ? toAppError(error).message : error instanceof Error ? error.message : t("chat.readFileFailed");
        }
      }
      if (next.length > 0) setAttachments((current) => [...current, ...next]);
      setAttachError(notice);
    } finally {
      readingRef.current = false;
      setReadingFiles(false);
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
    if (streaming || readingRef.current) return;
    const text = draft.trim();
    if (!text && attachments.length === 0) return;
    if (visionBlocked) {
      setAttachError(t("chat.visionRequired"));
      return;
    }
    if (!activeTarget) {
      void sendChat(text, attachments, confirm);
      return;
    }
    void sendChat(text, attachments, confirm, () => {
      setDraft((current) => current.trim() === text ? "" : current);
      setComposing(false);
      setAttachError(null);
      setAttachments((current) => current === attachments ? [] : current);
    });
  };

  return (
    <div ref={skillsRef} className="relative w-full">
      {skillsOpen ? (
        <div
          data-skills-popover
          className="absolute bottom-full left-0 z-30 mb-2 w-[292px] overflow-hidden rounded-lg border border-line bg-surface-1 shadow-[0_16px_40px_rgba(0,0,0,0.45)]"
        >
          <div className="border-b border-line px-2.5 py-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[11.5px] font-medium text-ink">
                {t("chat.skillsTitle")}
              </span>
              <span className="font-mono text-[10px] text-ink-3">
                {activeSkills.length}
              </span>
            </div>
            <div className="relative mt-1.5">
              <Search
                size={11}
                strokeWidth={1.8}
                className="pointer-events-none absolute left-2 top-1/2 -translate-y-1/2 text-ink-3"
              />
              <input
                autoFocus
                value={skillQuery}
                spellCheck={false}
                onChange={(event) => setSkillQuery(event.target.value)}
                placeholder={t("chat.skillsSearch")}
                aria-label={t("chat.skillsSearch")}
                className="h-7 w-full rounded-md border border-line bg-surface-2 pl-7 pr-2 text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
              />
            </div>
          </div>
          <div className="max-h-[220px] overflow-y-auto p-1">
            {skillsLoading ? (
              <div className="px-2 py-2 text-[10.5px] text-ink-3">
                {t("chat.skillsLoading")}
              </div>
            ) : skillsError ? (
              <div className="px-2 py-2 text-[10.5px] text-[#F87171]">
                {skillsError}
              </div>
            ) : (
              filteredSkills.map((skill) => (
                <label
                  key={skill.id}
                  className="flex cursor-pointer items-start gap-2 rounded px-1.5 py-1.5 transition-colors hover:bg-surface-3"
                >
                  <input
                    type="checkbox"
                    checked={activeSkills.includes(skill.id)}
                    onChange={() => toggleSkill(skill.id)}
                    className="mt-0.5 h-3.5 w-3.5 shrink-0 accent-[#8B5CF6]"
                  />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[11.5px] text-ink">
                      {skill.name}
                    </span>
                    <span className="mt-0.5 block text-[10.5px] leading-snug text-ink-3">
                      {skill.description}
                    </span>
                  </span>
                  <span className="shrink-0 font-mono text-[9.5px] text-ink-3">
                    {skill.tokens}
                  </span>
                </label>
              ))
            )}
          </div>
          {contextPercent > 25 ? (
            <div className="border-t border-line bg-[#F59E0B]/10 px-2.5 py-1.5 text-[10.5px] leading-snug text-[#FBBF24]">
              {t("chat.skillsContextWarning", { n: contextPercent })}
            </div>
          ) : null}
          <div className="flex items-center justify-between gap-2 border-t border-line px-2.5 py-1.5">
            <span className="text-[10px] text-ink-3">
              {t("chat.skillsScope")}
            </span>
            <button
              type="button"
              data-skills-configure
              onClick={openSkillsSettings}
              className="shrink-0 text-[10px] text-ink-3 transition-colors hover:text-ink"
            >
              {t("chat.skillsConfigure")}
            </button>
          </div>
        </div>
      ) : null}

      <div className="rounded-lg border border-line bg-surface-2 transition-[border-color,box-shadow] duration-150 focus-within:border-line-strong focus-within:ring-1 focus-within:ring-accent/35">
        {attachments.length > 0 ? (
          <div className="flex flex-wrap gap-1.5 px-3 pt-2.5">
            {attachments.map((attachment) => attachment.kind === "pdf" ? (
              <PdfChip key={attachment.id} attachment={attachment}
                onRemove={() => setAttachments((current) => current.filter((item) => item.id !== attachment.id))} />
            ) : (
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
            if (files.some((file) => isPdf(file) || isImage(file) || isTextFile(file))) {
              event.preventDefault();
              void addFiles(files);
            }
          }}
          onFocus={() => {
            setSkillsOpen(false);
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
            <motion.button
              type="button"
              onClick={() => setSkillsOpen((open) => !open)}
              disabled={Boolean(streaming) || workspaceBusy}
              data-chat-skills
              whileTap={{ scale: 0.98 }}
              transition={snap}
              aria-expanded={skillsOpen}
              aria-haspopup="dialog"
              aria-label={t("chat.skillsAria", { n: activeSkills.length })}
              className={cn(
                "flex h-6 items-center gap-1.5 rounded px-2 text-[11px] transition-colors disabled:opacity-60",
                activeSkills.length > 0
                  ? "bg-accent/15 text-accent-hover ring-1 ring-inset ring-accent/30"
                  : "text-ink-3 hover:bg-surface-3 hover:text-ink-2",
              )}
            >
              <Sparkles size={12} strokeWidth={1.8} />
              <span>{t("chat.skills")}</span>
              {activeSkills.length > 0 ? (
                <span className="min-w-[14px] rounded-full bg-accent px-1 text-center font-mono text-[9px] leading-[14px] text-white">
                  {activeSkills.length}
                </span>
              ) : null}
            </motion.button>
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
              disabled={readingFiles}
              title={t("chat.attachFileTitle")}
              aria-label={t("chat.attachFile")}
              className="grid h-6 w-6 place-items-center rounded text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
            >
              <ImagePlus size={13} strokeWidth={1.8} />
            </button>
            <input
              ref={fileRef}
              type="file"
              accept="image/png,image/jpeg,image/webp,application/pdf,.pdf,text/*,.md,.json,.csv,.txt,.log,.xml,.yaml,.yml,.toml,.ts,.tsx,.js,.jsx,.rs,.py,.go,.java,.c,.h,.cpp,.hpp,.sh,.ps1,.sql"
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
                disabled={readingFiles}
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

      {readingFiles ? (
        <p role="status" className="mt-2 text-[11px] text-ink-2">{t("chat.attachmentReading")}</p>
      ) : null}
      <AnimatePresence>
        {attachError ? (
          <motion.p
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.14 }}
            role="status"
            className="mt-2 text-[11px] text-ink-2"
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
            {activeTarget ? t("chat.modelStartsOnSend") : t("chat.selectModelToSend")}
          </motion.p>
        ) : null}
      </AnimatePresence>
    </div>
  );
}
