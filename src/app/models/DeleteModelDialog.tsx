import { useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AlertCircle, X } from "lucide-react";
import { CompanionSlot } from "@/components/CompanionSlot";
import { useT } from "@/i18n";
import { ipc, toAppError } from "@/ipc/client";
import type { DeleteReport, LocalModel } from "@/ipc/contracts";
import { spring } from "@/lib/motion";
import { displayName, formatBytes } from "./format";

interface DeleteModelDialogProps {
  model: LocalModel;
  open: boolean;
  onClose: () => void;
  onDeleted: () => void;
}

export function DeleteModelDialog({
  model,
  open,
  onClose,
  onDeleted,
}: DeleteModelDialogProps) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [scared, setScared] = useState(false);
  const [report, setReport] = useState<DeleteReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  const run = async (deleteFiles: boolean) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    setReport(null);
    try {
      const result = await ipc.modelsDelete(model.id, deleteFiles);
      if (result.verifiedDeleted) {
        onDeleted();
        onClose();
        return;
      }
      setReport(result);
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <AnimatePresence>
      {open ? (
        <motion.div
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 px-6"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.14 }}
          onMouseDown={(event) => {
            if (event.target === event.currentTarget && !busy) onClose();
          }}
        >
          <motion.div
            role="dialog"
            aria-modal="true"
            aria-labelledby="delete-model-title"
            initial={{ opacity: 0, scale: 0.98 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.98 }}
            transition={spring}
            className="w-full max-w-[420px] rounded-lg border border-line bg-surface-1"
          >
            <div className="flex items-start justify-between gap-4 border-b border-line px-4 py-3">
              <div className="flex min-w-0 items-center gap-3">
                <CompanionSlot size={36} state={scared ? "scared" : "idle"} />
                <div className="min-w-0">
                  <div
                    id="delete-model-title"
                    className="text-[13px] text-ink"
                  >
                    {t("models.deleteTitle")}
                  </div>
                  <div className="mt-0.5 truncate text-[11.5px] text-ink-3">
                    {displayName(model.name)}
                  </div>
                </div>
              </div>
              <button
                type="button"
                onClick={onClose}
                disabled={busy}
                aria-label={t("common.close")}
                className="flex h-6 w-6 shrink-0 items-center justify-center rounded text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-50"
              >
                <X size={14} />
              </button>
            </div>

            <div className="px-4 py-3.5">
              {report ? (
                <div>
                  <div className="flex items-start gap-2 text-[11.5px] leading-relaxed text-[#DC2626]">
                    <AlertCircle size={14} className="mt-0.5 shrink-0" />
                    <span>
                      {t("models.deletePartial", {
                        n: report.remainingPaths.length,
                      })}
                    </span>
                  </div>
                  <ul className="mt-2 max-h-28 space-y-1 overflow-y-auto font-mono text-[10px] leading-relaxed break-all text-ink-3">
                    {report.remainingPaths.map((path) => (
                      <li key={path}>{path}</li>
                    ))}
                  </ul>
                  <button
                    type="button"
                    onClick={onClose}
                    className="mt-4 h-8 w-full rounded-md border border-line text-[12px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                  >
                    {t("models.gotIt")}
                  </button>
                </div>
              ) : (
                <>
                  {!model.source.startsWith("external:") ? <p className="text-[11.5px] leading-relaxed text-ink-3">
                    {t("models.deleteBody", {
                      size: formatBytes(model.sizeBytes),
                    })}
                  </p> : null}
                  {error ? (
                    <div className="mt-2 flex items-start gap-1.5 text-[11.5px] leading-relaxed text-[#DC2626]">
                      <AlertCircle size={13} className="mt-0.5 shrink-0" />
                      <span>{error}</span>
                    </div>
                  ) : null}
                  <div className="mt-4 flex flex-col gap-1.5">
                    {!model.source.startsWith("external:") ? <button
                      type="button"
                      disabled={busy}
                      onClick={() => run(true)}
                      onMouseEnter={() => setScared(true)}
                      onMouseLeave={() => setScared(false)}
                      onFocus={() => setScared(true)}
                      onBlur={() => setScared(false)}
                      className="h-8 rounded-md border border-[#DC2626]/40 px-3 text-[12px] text-[#DC2626] transition-colors hover:bg-[#DC2626]/10 disabled:opacity-50"
                    >
                      {busy
                        ? t("models.deleting")
                        : t("models.deleteFiles", {
                            size: formatBytes(model.sizeBytes),
                          })}
                    </button> : null}
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => run(false)}
                      className="h-8 rounded-md border border-line px-3 text-[12px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-50"
                    >
                      {t("models.removeFromLibrary")}
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={onClose}
                      className="h-8 text-[11.5px] text-ink-3 transition-colors hover:text-ink-2 disabled:opacity-50"
                    >
                      {t("common.cancel")}
                    </button>
                  </div>
                </>
              )}
            </div>
          </motion.div>
        </motion.div>
      ) : null}
    </AnimatePresence>
  );
}
