import { useEffect, useState } from "react";
import { motion } from "framer-motion";
import { ChevronRight } from "lucide-react";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";

export function ReasoningBlock({
  text,
  streaming,
  startedAtMs,
  durationMs,
}: {
  text: string;
  streaming: boolean;
  startedAtMs?: number;
  durationMs?: number | null;
}) {
  const [open, setOpen] = useState(streaming);
  const [now, setNow] = useState(Date.now());
  const t = useT();

  useEffect(() => {
    if (!streaming) {
      setOpen(false);
      return;
    }
    setOpen(true);
    const timer = window.setInterval(() => setNow(Date.now()), 200);
    return () => window.clearInterval(timer);
  }, [streaming]);

  const seconds = streaming
    ? Math.max(0, (now - (startedAtMs ?? now)) / 1000)
    : (durationMs ?? 0) / 1000;

  if (!text.trim()) return null;

  return (
    <div className="mb-2.5" data-reasoning>
      <button
        type="button"
        onClick={() => setOpen((value) => !value)}
        aria-expanded={open}
        className="flex h-6 items-center gap-1 text-[11px] text-ink-3 transition-colors hover:text-ink-2"
      >
        <ChevronRight
          size={12}
          strokeWidth={1.8}
          className={cn("transition-transform", open && "rotate-90")}
        />
        <span>
          {!streaming && durationMs == null
            ? t("chat.reasoningTitle")
            : t("chat.reasoningFor", { s: seconds.toFixed(1) })}
        </span>
        {streaming ? (
          <motion.span
            aria-hidden="true"
            animate={{ opacity: [0.25, 0.9, 0.25] }}
            transition={{ duration: 1.6, repeat: Infinity }}
            className="h-1 w-1 rounded-full bg-accent"
          />
        ) : null}
      </button>
      {open ? (
        <div className="mt-1.5 whitespace-pre-wrap border-l border-line pl-3 text-[11.5px] leading-[1.65] text-ink-3">
          {text}
        </div>
      ) : null}
    </div>
  );
}
