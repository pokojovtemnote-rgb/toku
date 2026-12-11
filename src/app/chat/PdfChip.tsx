import { FileText, X } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import { useI18n, useT } from "@/i18n";
import type { PdfAttachment } from "@/ipc/contracts";

export function PdfChip({
  attachment,
  onRemove,
}: {
  attachment: PdfAttachment;
  onRemove?: () => void;
}) {
  const { locale } = useI18n();
  const t = useT();
  const [previewOpen, setPreviewOpen] = useState(false);
  const titleId = useId();
  const metaId = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const bytes = new TextEncoder().encode(attachment.text).length;
  const meta = t("chat.pdf.meta", {
    pages: t("chat.pdf.pages", { count: attachment.pageCount.toLocaleString(locale) }),
    size: t("chat.pdf.textSize", {
      count: (bytes / 1024).toLocaleString(locale, { maximumFractionDigits: 2 }),
    }),
  });

  useEffect(() => {
    if (!previewOpen) return;
    const modal = dialog.current;
    const opener = trigger.current;
    modal?.showModal();
    return () => {
      modal?.close();
      opener?.focus();
    };
  }, [previewOpen]);

  return (
    <div data-pdf-chip className="flex min-w-0 max-w-full items-center rounded-md border border-line bg-surface-1">
      <button
        ref={trigger}
        type="button"
        aria-haspopup="dialog"
        aria-describedby={metaId}
        aria-label={t("chat.pdf.preview", { name: attachment.name })}
        onClick={() => setPreviewOpen(true)}
        className="flex min-w-0 items-center gap-2 rounded-md px-2 py-1 text-left hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-accent"
      >
        <FileText size={14} className="shrink-0 text-accent-hover" />
        <span className="min-w-0">
          <span className="block max-w-[190px] truncate text-[11px] text-ink" title={attachment.name}>
            {attachment.name}
          </span>
          <span id={metaId} className="block text-[10px] tabular-nums text-ink-2">
            {meta}{attachment.truncated ? " · " + t("chat.pdf.shortened") : null}
          </span>
        </span>
      </button>
      {onRemove ? (
        <button
          type="button"
          aria-label={t("chat.removeAttachment", { name: attachment.name })}
          onClick={onRemove}
          className="mr-1 grid size-6 shrink-0 place-items-center rounded text-ink-2 hover:bg-surface-3 hover:text-ink focus-visible:outline-2 focus-visible:outline-accent"
        >
          <X size={12} />
        </button>
      ) : null}
      {previewOpen ? (
        <dialog
          ref={dialog}
          aria-labelledby={titleId}
          onCancel={(event) => {
            event.preventDefault();
            setPreviewOpen(false);
          }}
          className="fixed inset-0 m-auto max-h-[85vh] w-[min(42rem,calc(100%_-_2rem))] max-w-none overflow-hidden rounded-xl border border-line-strong bg-surface-1 p-0 text-ink shadow-2xl backdrop:bg-black/70"
        >
          <section className="flex max-h-[85vh] flex-col">
            <header className="flex shrink-0 items-start justify-between gap-3 border-b border-line px-5 py-3">
              <div className="min-w-0">
                <h2 id={titleId} className="text-sm font-medium">{t("chat.pdf.name")}</h2>
                <p className="truncate text-xs text-ink-2" title={attachment.name}>{attachment.name}</p>
                <p className="text-xs tabular-nums text-ink-2">{meta}</p>
              </div>
              <button
                type="button"
                aria-label={t("common.close")}
                onClick={() => setPreviewOpen(false)}
                className="grid size-7 shrink-0 place-items-center rounded text-ink-2 hover:bg-surface-3 hover:text-ink focus-visible:outline-2 focus-visible:outline-accent"
              >
                <X size={15} />
              </button>
            </header>
            {attachment.truncated ? (
              <p className="shrink-0 border-b border-line px-5 py-2 text-xs text-ink-2">
                {t("chat.pdf.truncated")}
              </p>
            ) : null}
            <pre
              tabIndex={0}
              className="min-h-0 overflow-y-auto whitespace-pre-wrap [overflow-wrap:anywhere] px-5 py-4 font-mono text-xs leading-relaxed text-ink focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
            >
              {attachment.text}
            </pre>
          </section>
        </dialog>
      ) : null}
    </div>
  );
}
