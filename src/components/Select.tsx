import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "@/lib/cn";
import { fade } from "@/lib/motion";

export interface SelectOption {
  value: string;
  label: string;
}

interface SelectProps {
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  label: string;
  className?: string;
}

export function Select({
  value,
  options,
  onChange,
  label,
  className,
}: SelectProps) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const selected = options.find((option) => option.value === value);

  useEffect(() => {
    if (!open) return;

    const onPointerDown = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };

    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const current =
      listRef.current?.querySelector<HTMLButtonElement>(
        '[aria-selected="true"]',
      ) ?? listRef.current?.querySelector<HTMLButtonElement>("button");
    current?.focus();
  }, [open]);

  const move = (direction: 1 | -1) => {
    const items = [
      ...(listRef.current?.querySelectorAll<HTMLButtonElement>(
        '[role="option"]',
      ) ?? []),
    ];
    if (items.length === 0) return;
    const index = items.findIndex((item) => item === document.activeElement);
    const next = (index + direction + items.length) % items.length;
    items[next]?.focus();
  };

  return (
    <div ref={rootRef} className={cn("relative", className)}>
      <button
        ref={triggerRef}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={label}
        onClick={() => setOpen((value) => !value)}
        className="flex h-7 w-full items-center justify-between gap-2 rounded border border-line bg-surface-2 pl-2 pr-1.5 text-[12px] text-ink-2 transition-colors hover:border-line-strong focus:border-line-strong focus:outline-none"
      >
        <span className="truncate">{selected?.label ?? value}</span>
        <ChevronDown
          size={12}
          strokeWidth={1.8}
          className={cn(
            "shrink-0 text-ink-3 transition-transform duration-150",
            open && "rotate-180",
          )}
        />
      </button>

      <AnimatePresence>
        {open ? (
          <motion.div
            ref={listRef}
            role="listbox"
            aria-label={label}
            initial={{ opacity: 0, scale: 0.98, y: -2 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.98, y: -2 }}
            transition={fade}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown") {
                event.preventDefault();
                move(1);
              } else if (event.key === "ArrowUp") {
                event.preventDefault();
                move(-1);
              } else if (event.key === "Home") {
                event.preventDefault();
                listRef.current
                  ?.querySelector<HTMLButtonElement>('[role="option"]')
                  ?.focus();
              } else if (event.key === "End") {
                event.preventDefault();
                const items = listRef.current?.querySelectorAll<HTMLButtonElement>(
                  '[role="option"]',
                );
                items?.[items.length - 1]?.focus();
              } else if (event.key === "Tab") {
                setOpen(false);
              }
            }}
            className="absolute right-0 top-full z-50 mt-1 min-w-full overflow-hidden rounded-md border border-line-strong bg-surface-3 py-1"
          >
            {options.map((option) => {
              const active = option.value === value;
              return (
                <button
                  key={option.value}
                  type="button"
                  role="option"
                  aria-selected={active}
                  onClick={() => {
                    onChange(option.value);
                    setOpen(false);
                  }}
                  className={cn(
                    "flex h-7 w-full items-center justify-between gap-3 px-2 text-left text-[12px] transition-colors hover:bg-surface-2 focus:bg-surface-2 focus:outline-none",
                    active ? "text-ink" : "text-ink-2",
                  )}
                >
                  <span className="truncate">{option.label}</span>
                  {active ? (
                    <Check
                      size={12}
                      strokeWidth={2}
                      className="shrink-0 text-accent"
                    />
                  ) : null}
                </button>
              );
            })}
          </motion.div>
        ) : null}
      </AnimatePresence>
    </div>
  );
}
