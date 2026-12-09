import { ArrowRight } from "lucide-react";
import { motion, useReducedMotion } from "framer-motion";
import { useModelName } from "@/app/models/useModelName";
import { CompanionSlot } from "@/components/CompanionSlot";
import type { CompanionState } from "@/components/TokuCompanion";
import { useT } from "@/i18n";
import { useUi } from "@/store/ui";

const FLIGHT = { type: "spring" as const, stiffness: 260, damping: 28, mass: 0.9 };

export function EmptyState() {
  const hintAt = useUi((s) => s.modelHintAt);
  const composing = useUi((s) => s.composing);
  const visionActive = useUi((s) => s.visionActive);
  const tools = useUi((s) => s.tools);
  const setView = useUi((s) => s.setView);
  const name = useModelName();
  const reduced = useReducedMotion();
  const t = useT();
  const anyTool = Object.values(tools).some(Boolean);
  const state: CompanionState = visionActive
    ? "vision"
    : anyTool
      ? "tools"
      : composing
        ? "listening"
        : "idle";
  const companion = (
    <CompanionSlot
      size={80}
      state={state}
      className="mb-4"
      track
    />
  );

  return (
    <div className="flex flex-col items-center" data-toku-home>
      {reduced ? (
        companion
      ) : (
        <motion.div
          layoutId="toku-active-companion"
          transition={FLIGHT}
          className="flex justify-center"
        >
          {companion}
        </motion.div>
      )}
      <div className="text-[14px] font-medium tracking-[-0.01em] text-ink">
        Toku
      </div>

      <div className="relative mt-5">
        {hintAt ? (
          <motion.span
            key={hintAt}
            aria-hidden="true"
            initial={{ opacity: 0.65, scale: 1 }}
            animate={{ opacity: 0, scale: 1.045 }}
            transition={{ duration: 0.55, ease: "easeOut" }}
            className="pointer-events-none absolute -inset-px rounded-md border border-accent"
          />
        ) : null}
        <button
          type="button"
          onClick={() => setView("models")}
          className="flex h-8 items-center gap-2 rounded-md border border-line bg-surface-2 px-2.5 text-[12px] text-ink-2 transition-colors hover:border-line-strong hover:text-ink"
        >
          <span
            className={`h-1.5 w-1.5 shrink-0 rounded-full ${
              name ? "bg-accent" : "bg-ink-3"
            }`}
          />
          <span className="max-w-[240px] truncate">
            {name ?? t("chat.noModel")}
          </span>
          <span className="mx-0.5 h-3 w-px bg-line" />
          <span className="text-ink-3">{name ? t("chat.changeModel") : t("chat.openCatalog")}</span>
          <ArrowRight size={12} strokeWidth={1.8} className="text-ink-3" />
        </button>
      </div>
    </div>
  );
}
