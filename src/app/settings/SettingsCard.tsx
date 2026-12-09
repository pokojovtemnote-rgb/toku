import type { ReactNode } from "react";
import { motion, useReducedMotion } from "framer-motion";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";

/** Grouped macOS-style list card with an optional small caption above it. */
export function SettingsCard({
  label,
  children,
  className,
}: {
  label?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section>
      {label ? (
        <h2 className="px-1 pb-1.5 text-[11px] font-medium tracking-[0.01em] text-ink-3">
          {label}
        </h2>
      ) : null}
      <div
        className={cn(
          "rounded-xl border border-line bg-surface-1 px-4 shadow-[inset_0_1px_0_rgba(255,255,255,0.02)]",
          "[&_*:last-child]:border-b-0",
          className,
        )}
      >
        {children}
      </div>
    </section>
  );
}

/** Title + description row with a trailing control. */
export function SettingRow({
  title,
  description,
  children,
}: {
  title: string;
  description?: string;
  children?: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-6 border-b border-line py-3 last:border-b-0">
      <div className="min-w-0">
        <div className="text-[12.5px] text-ink">{title}</div>
        {description ? (
          <div className="mt-0.5 text-[11.5px] leading-snug text-ink-3">
            {description}
          </div>
        ) : null}
      </div>
      {children ? <div className="shrink-0">{children}</div> : null}
    </div>
  );
}

/** Read-only explanation row. */
export function SettingNote({
  title,
  description,
}: {
  title?: string;
  description?: string;
}) {
  return (
    <div className="border-b border-line py-3 last:border-b-0">
      {title ? (
        <div className="text-[12.5px] text-ink">{title}</div>
      ) : null}
      {description ? (
        <div
          className={cn(
            "text-[11.5px] leading-relaxed text-ink-3",
            title && "mt-0.5",
          )}
        >
          {description}
        </div>
      ) : null}
    </div>
  );
}

/** Label on the left, monospace value on the right. */
export function SettingValueRow({
  label,
  value,
}: {
  label: string;
  value: string;
}) {
  return (
    <div className="flex items-center justify-between gap-6 border-b border-line py-3 last:border-b-0">
      <span className="text-[12.5px] text-ink">{label}</span>
      <span className="truncate font-mono text-[11.5px] text-ink-2">
        {value}
      </span>
    </div>
  );
}

/** Small switch with a spring-driven knob. */
export function SettingsSwitch({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  const reduced = useReducedMotion();
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative h-[22px] w-[38px] shrink-0 rounded-full border transition-colors",
        checked
          ? "border-accent/40 bg-accent"
          : "border-line bg-surface-3 hover:border-line-strong",
        disabled && "opacity-50",
      )}
    >
      <motion.span
        animate={{ x: checked ? 16 : 0 }}
        transition={reduced ? { duration: 0 } : spring}
        className="absolute left-[2px] top-[2px] block h-4 w-4 rounded-full bg-white shadow-[0_1px_2px_rgba(0,0,0,0.35)]"
      />
    </button>
  );
}

export interface SegmentedOption {
  value: string;
  label: string;
  mono?: boolean;
}

/** Segmented control sharing one sliding indicator through a layoutId. */
export function Segmented({
  value,
  options,
  onChange,
  layoutId,
  label,
  className,
}: {
  value: string;
  options: SegmentedOption[];
  onChange: (value: string) => void;
  layoutId: string;
  label: string;
  className?: string;
}) {
  const reduced = useReducedMotion();
  return (
    <div
      role="group"
      aria-label={label}
      className={cn(
        "flex items-center gap-0.5 rounded-lg border border-line bg-surface-2 p-0.5",
        className,
      )}
    >
      {options.map((option) => {
        const active = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            aria-pressed={active}
            onClick={() => onChange(option.value)}
            className={cn(
              "relative h-6 rounded-md px-2 text-[11px] transition-colors",
              option.mono && "font-mono text-[10.5px]",
              active ? "text-ink" : "text-ink-3 hover:text-ink-2",
            )}
          >
            {active ? (
              <motion.span
                layoutId={layoutId}
                transition={reduced ? { duration: 0 } : spring}
                className="absolute inset-0 rounded-md bg-surface-3"
              />
            ) : null}
            <span className="relative">{option.label}</span>
          </button>
        );
      })}
    </div>
  );
}
