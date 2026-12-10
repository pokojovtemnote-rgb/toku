import { useRef, useState } from "react";
import { ChevronRight, FileDiff, Globe2, Plug, SquareTerminal } from "lucide-react";
import { ipc, toAppError } from "@/ipc/client";
import type { ToolStatus } from "@/ipc/contracts";
import { useT } from "@/i18n";
import type { ChatKey } from "@/i18n/chat";
import { cn } from "@/lib/cn";
import { useUi, type ToolStep } from "@/store/ui";
import { WebImages } from "./WebImages";

const LABELS: Record<string, ChatKey> = {
  fs_list: "chat.tool.fsList",
  fs_read: "chat.tool.fsRead",
  fs_search: "chat.tool.fsSearch",
  fs_propose_edit: "chat.tool.fsProposeEdit",
  fs_write: "chat.createFile",
  fs_list_dir: "chat.tool.fsListDir",
  fs_read_file: "chat.tool.fsReadFile",
  fs_search_text: "chat.tool.fsSearchText",
  terminal_run: "chat.tool.terminalRun",
  web_search: "chat.tool.webSearch",
  web_fetch: "chat.tool.webFetch",
};

const STATUS: Record<ToolStatus, ChatKey> = {
  running: "chat.status.running",
  waiting: "chat.status.waiting",
  success: "chat.status.success",
  error: "chat.status.error",
  rejected: "chat.status.rejected",
  cancelled: "chat.status.cancelled",
  rolledBack: "chat.status.rolledBack",
};

const ACTION = "min-h-7 rounded border border-line px-2.5 text-[11px] font-medium focus-visible:outline-2 focus-visible:outline-accent disabled:opacity-45";
const CODE = "max-h-64 overflow-auto whitespace-pre-wrap break-words rounded border border-line bg-surface-1 px-2.5 py-2 font-mono text-[11px] leading-relaxed text-ink-2";

function object(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function text(value: unknown): string {
  if (typeof value === "string") return value;
  return value == null ? "" : JSON.stringify(value, null, 2);
}

function Sources({ result }: { result: unknown }) {
  const t = useT();
  const entries = Array.isArray(result) ? result : object(result)?.results ?? object(result)?.sources;
  if (!Array.isArray(entries)) return null;
  const sources = entries.flatMap((entry) => {
    const data = object(entry);
    if (typeof data?.url !== "string") return [];
    try {
      const url = new URL(data.url);
      if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) return [];
      return [{ url, title: typeof data.title === "string" ? data.title : url.hostname }];
    } catch {
      return [];
    }
  });
  if (!sources.length) return null;
  return (
    <ul className="flex flex-wrap gap-1.5" aria-label={t("chat.searchSources")}>
      {sources.map(({ url, title }, index) => (
        <li key={`${url.href}-${index}`} className="min-w-0 max-w-full">
          <a
            href={url.href}
            target="_blank"
            rel="noopener noreferrer"
            title={title}
            data-web-source
            className="flex max-w-full items-center gap-2 rounded border border-line px-2 py-1 text-[11px] text-ink-2 hover:border-accent/50 hover:text-ink"
          >
            <span className="shrink-0 text-accent-hover">{url.hostname}</span>
            <span className="truncate">{title}</span>
          </a>
        </li>
      ))}
    </ul>
  );
}

function Diff({ diff }: { diff: string }) {
  const t = useT();
  return (
    <pre className={cn(CODE, "whitespace-pre px-0")} aria-label={t("chat.fileDiff")} data-edit-diff>
      {diff.split("\n").map((line, index) => (
        <span
          key={index}
          className={cn(
            "block min-h-[1em] min-w-max px-2.5",
            line.startsWith("@@") && "text-accent-hover",
            line.startsWith("+") && !line.startsWith("+++") && "bg-emerald-500/10 text-emerald-300",
            line.startsWith("-") && !line.startsWith("---") && "bg-red-500/10 text-red-300",
          )}
        >
          {line}
        </span>
      ))}
    </pre>
  );
}

function TerminalOutput({ result }: { result: unknown }) {
  const t = useT();
  const output = object(result);
  if (!output || !("stdout" in output || "stderr" in output)) return <pre className={CODE}>{text(result)}</pre>;
  return (
    <div className="space-y-2" data-terminal-output>
      {(["stdout", "stderr"] as const).map((pipe) => (
        <div key={pipe}>
          <div className="mb-1 font-mono text-[10px] text-ink-3">{pipe}</div>
          <pre className={CODE}>{text(output[pipe]) || "—"}</pre>
        </div>
      ))}
      <p className="text-[11px] text-ink-3">
        {t("chat.exitCode", { code: text(output.exitCode ?? output.code) || "—" })}
      </p>
    </div>
  );
}

export function ToolCard({ step }: { step: ToolStep }) {
  const t = useT();
  const { approval } = step;
  const terminal = approval?.kind === "terminal" ? approval : null;
  const edit = approval?.kind === "edit" ? approval : null;
  const mcp = approval?.kind === "mcp" ? approval : null;
  const [draft, setDraft] = useState<string | null>(null);
  const [sent, setSent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);
  const markEditRolledBack = useUi((state) => state.markEditRolledBack);
  const command = draft ?? terminal?.command ?? "";
  const pending = step.status === "waiting" && !sent;
  const dangerous = terminal && (terminal.danger || (pending && command !== terminal.command));
  const Icon = step.name.startsWith("web_") ? Globe2
    : step.name.startsWith("terminal_") ? SquareTerminal
    : step.name.startsWith("fs_") ? FileDiff : Plug;
  const hasResult = step.result != null;
  const web = step.name.startsWith("web_");
  const query =
    web && object(step.arguments) && typeof object(step.arguments)?.query === "string"
      ? String(object(step.arguments)?.query)
      : "";
  const labelKey = LABELS[step.name];
  const create =
    edit !== null &&
    (edit.diff.startsWith("--- /dev/null") ||
      object(step)?.created === true ||
      object(step.result)?.created === true);

  const act = async (action: () => Promise<void>) => {
    if (inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const respond = (approve: boolean) => act(async () => {
    await ipc.toolRespond(step.streamId, step.callId, approve, approve && terminal ? command : undefined);
    setSent(true);
  });

  return (
    <article
      data-tool-card={step.name}
      data-tool-status={step.status}
      className={cn("min-w-0 rounded-md border bg-surface-2/55", dangerous ? "border-red-500/40" : "border-line")}
    >
      <header className="flex flex-wrap items-center gap-2 px-2.5 py-2 text-[11px]">
        <Icon size={14} className={dangerous ? "text-red-300" : "text-accent-hover"} aria-hidden />
        <span className="min-w-0 break-all font-medium text-ink">{create ? t("chat.createFile") : labelKey ? t(labelKey) : step.name}</span>
        <span className={cn("ml-auto text-ink-3", step.status === "error" && "text-red-300")} role="status">
          {sent && step.status === "waiting" ? t("chat.decisionMade") : t(STATUS[step.status])}
        </span>
        {step.durationMs !== undefined ? (
          <span className="font-mono text-ink-3">
            {step.durationMs} {t("common.millisecondsShort")}
          </span>
        ) : null}
      </header>
      <div className="space-y-2 px-2.5 pb-2.5">
        {web ? (
          <div className="space-y-1.5" data-web-card>
            <div className="flex min-w-0 items-center gap-2 text-[11px]">
              <span className="shrink-0 text-ink-3">{t("chat.arguments")}:</span>
              <span className="min-w-0 truncate font-mono text-[11px] text-ink-2">
                {query || "—"}
              </span>
            </div>
                {step.name === "web_search" ? <WebImages result={step.display ?? step.result} /> : null}
                {step.name === "web_search" ? <Sources result={step.result} /> : null}
            <details className="group rounded border border-line bg-surface-1">
              <summary className="flex cursor-pointer items-center gap-1 px-2 py-1 text-[11px] text-ink-3">
                <ChevronRight size={12} className="group-open:rotate-90" />
                {t("chat.details")}
              </summary>
              <div className="space-y-2 border-t border-line p-2">
                {step.arguments != null ? (
                  <pre className={CODE}>{text(step.arguments)}</pre>
                ) : null}
                {hasResult ? <pre className={CODE}>{text(step.result)}</pre> : null}
              </div>
            </details>
          </div>
        ) : null}
        {!web && terminal ? (
          <div className="space-y-1.5">
            <div className="break-all font-mono text-[11px] text-ink-3">{terminal.cwd}</div>
            {!web && pending ? (
              <textarea
                aria-label={t("chat.terminalCommand")}
                spellCheck={false}
                value={command}
                disabled={busy}
                onChange={(event) => setDraft(event.target.value)}
                rows={Math.min(8, Math.max(2, command.split("\n").length))}
                className={cn(CODE, "block w-full resize-y focus-visible:outline-2 focus-visible:outline-accent")}
              />
            ) : <pre className={CODE}>{command}</pre>}
            <p className={cn("text-[11px] text-ink-3", dangerous && "text-red-300")}>
              {dangerous ? <>{t("chat.terminalWarningDanger")} </> : null}
              {t("chat.terminalWarning")}
            </p>
          </div>
        ) : null}
        {!web && edit ? (
          <details className="group" open>
            <summary className="mb-1.5 cursor-pointer break-all font-mono text-[11px] text-ink-2">{edit.path}</summary>
            <Diff diff={edit.diff} />
          </details>
        ) : null}
        {!web && mcp ? (
          <p className="rounded border border-line bg-surface-1 px-2.5 py-1.5 font-mono text-[11px] text-ink-2">
            {mcp.server} <span className="text-ink-3">·</span> {mcp.tool}
          </p>
        ) : null}
        {!web && step.arguments != null && !terminal && !edit ? (
          <details className="group">
            <summary className="flex cursor-pointer items-center gap-1 text-[11px] text-ink-3">
              <ChevronRight size={12} className="group-open:rotate-90" /> {t("chat.arguments")}
            </summary>
            <pre className={cn(CODE, "mt-1")}>{text(step.arguments)}</pre>
          </details>
        ) : null}
        {!web && pending ? (
          <div className="flex flex-wrap gap-1.5">
            <button type="button" className={cn(ACTION, dangerous ? "border-red-500/50 text-red-300" : "border-accent/40 bg-accent/15 text-ink")}
              disabled={busy || (terminal !== null && !command.trim())}
              onClick={(event) => { if (event.isTrusted) void respond(true); }}>
              {create ? t("chat.createFile") : edit ? t("common.apply") : terminal ? t("chat.runOnce") : t("chat.allowOnce")}
            </button>
            <button type="button" className={cn(ACTION, "text-ink-2")} disabled={busy} onClick={() => void respond(false)}>
              {t("chat.reject")}
            </button>
          </div>
        ) : null}
        {!web && edit && step.status === "success" ? (
          <button type="button" className={cn(ACTION, "text-ink-2")} disabled={busy} onClick={(event) => {
            if (!event.isTrusted) return;
            void act(async () => {
              await ipc.rollbackEdit(edit.editId);
              markEditRolledBack(step.streamId, step.callId);
            });
          }}>
            {t("chat.rollback")}
          </button>
        ) : null}
        {!web && hasResult ? (
          <details>
            <summary className="cursor-pointer text-[11px] text-ink-3">
              {terminal ? t("chat.commandOutput") : t("chat.result")}
            </summary>
            <div className="mt-1.5">
              {terminal ? <TerminalOutput result={step.result} /> : <pre className={CODE}>{text(step.result)}</pre>}
            </div>
          </details>
        ) : null}
        {error ? <p role="alert" className="text-[11px] text-red-300">{error}</p> : null}
      </div>
    </article>
  );
}
