import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import type { ReactNode } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { useT } from "@/i18n";
import { spring } from "@/lib/motion";
import { cn } from "@/lib/cn";

export interface ConfirmOptions {
  title: string;
  description?: ReactNode;
  confirmLabel?: string;
  cancelLabel?: string;
  destructive?: boolean;
  initialFocus?: "cancel" | "confirm";
}

export type ConfirmFn = (options: ConfirmOptions) => Promise<boolean>;

interface PendingConfirm extends ConfirmOptions {
  resolve: (confirmed: boolean) => void;
}

const ConfirmContext = createContext<ConfirmFn | null>(null);

/**
 * Dark, Toku-styled replacement for window.confirm.
 * Renders a single dialog at a time and queues overlapping requests.
 */
export function ConfirmProvider({ children }: { children: ReactNode }) {
  const t = useT();
  const reduced = useReducedMotion() ?? false;
  const queue = useRef<PendingConfirm[]>([]);
  const mounted = useRef(true);
  const confirmRef = useRef<HTMLButtonElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const [current, setCurrent] = useState<PendingConfirm | null>(null);

  const confirm = useCallback<ConfirmFn>((options) => {
    return new Promise<boolean>((resolve) => {
      if (!mounted.current) {
        resolve(false);
        return;
      }
      const item: PendingConfirm = { ...options, resolve };
      queue.current.push(item);
      if (queue.current.length === 1) setCurrent(item);
    });
  }, []);

  const settle = useCallback((confirmed: boolean) => {
    const [head, ...rest] = queue.current;
    queue.current = rest;
    head?.resolve(confirmed);
    setCurrent(rest[0] ?? null);
  }, []);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      const pending = queue.current;
      queue.current = [];
      for (const item of pending) item.resolve(false);
    };
  }, []);

  useEffect(() => {
    if (!current) return;
    (current.initialFocus === "cancel" ? cancelRef : confirmRef).current?.focus();
  }, [current]);

  useEffect(() => {
    if (!current) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        settle(false);
      } else if (event.key === "Enter" && event.repeat) {
        event.preventDefault();
        event.stopPropagation();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [current, settle]);

  return (
    <ConfirmContext.Provider value={confirm}>
      {children}
      <AnimatePresence>
        {current ? (
          <motion.div
            key="confirm-dialog"
            className="fixed inset-0 z-[80] flex items-center justify-center bg-black/60 p-6"
            initial={reduced ? false : { opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: reduced ? 0 : 0.14 }}
            onMouseDown={(event) => {
              if (event.target === event.currentTarget) settle(false);
            }}
          >
            <motion.div
              role="dialog"
              aria-modal="true"
              aria-labelledby="confirm-dialog-title"
              aria-describedby={
                current.description ? "confirm-dialog-description" : undefined
              }
              data-confirm-dialog
              initial={reduced ? false : { opacity: 0, y: 8, scale: 0.98 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={reduced ? { opacity: 0 } : { opacity: 0, y: 4, scale: 0.99 }}
              transition={reduced ? { duration: 0 } : spring}
              className="w-full max-w-[380px] rounded-xl border border-line bg-surface-1 shadow-2xl"
            >
              <div className="px-4 pt-4 pb-3">
                <div
                  id="confirm-dialog-title"
                  className="text-[13px] font-medium text-ink"
                >
                  {current.title}
                </div>
                {current.description ? (
                  <p
                    id="confirm-dialog-description"
                    className="mt-1.5 text-[11.5px] leading-relaxed text-ink-3"
                  >
                    {current.description}
                  </p>
                ) : null}
              </div>
              <div className="flex items-center justify-end gap-1.5 border-t border-line px-4 py-3">
                <button
                  ref={cancelRef}
                  type="button"
                  onClick={() => settle(false)}
                  className="h-7 rounded-md border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-line-strong"
                >
                  {current.cancelLabel ?? t("common.cancel")}
                </button>
                <button
                  ref={confirmRef}
                  type="button"
                  onClick={() => settle(true)}
                  className={cn(
                    "h-7 rounded-md px-3 text-[11.5px] transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 disabled:opacity-50",
                    current.destructive
                      ? "border border-[#DC2626]/40 bg-[#DC2626]/10 text-[#FCA5A5] hover:bg-[#DC2626]/20 focus-visible:outline-[#DC2626]"
                      : "bg-accent text-white hover:bg-accent-hover focus-visible:outline-accent",
                  )}
                >
                  {current.confirmLabel ?? t("common.confirm")}
                </button>
              </div>
            </motion.div>
          </motion.div>
        ) : null}
      </AnimatePresence>
    </ConfirmContext.Provider>
  );
}

export function useConfirm(): ConfirmFn {
  const confirm = useContext(ConfirmContext);
  if (!confirm) {
    throw new Error("useConfirm must be used inside ConfirmProvider");
  }
  return confirm;
}
