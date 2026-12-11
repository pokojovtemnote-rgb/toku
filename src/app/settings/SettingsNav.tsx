import { useUpdates } from "@/store/updates";
import { motion, useReducedMotion } from "framer-motion";
import {
  Cloud,
  Cpu,
  Info,
  Plug,
  Search,
  Settings2,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useT } from "@/i18n";
import type { TKey } from "@/i18n";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";

export type SettingsSection =
  | "general"
  | "engine"
  | "providers"
  | "agent"
  | "search"
  | "mcp"
  | "skills"
  | "about";

interface Tint {
  background: string;
  border: string;
  foreground: string;
}

const TINTS: Record<
  "violet" | "sky" | "emerald" | "amber" | "rose" | "zinc",
  Tint
> = {
  violet: {
    background: "rgba(139, 92, 246, 0.14)",
    border: "rgba(167, 139, 250, 0.24)",
    foreground: "#B7A4F7",
  },
  sky: {
    background: "rgba(56, 189, 248, 0.12)",
    border: "rgba(125, 211, 252, 0.22)",
    foreground: "#8ACFEF",
  },
  emerald: {
    background: "rgba(52, 211, 153, 0.12)",
    border: "rgba(110, 231, 183, 0.22)",
    foreground: "#84D9BA",
  },
  amber: {
    background: "rgba(245, 158, 11, 0.12)",
    border: "rgba(252, 211, 77, 0.22)",
    foreground: "#E4C583",
  },
  rose: {
    background: "rgba(244, 63, 94, 0.12)",
    border: "rgba(253, 164, 175, 0.22)",
    foreground: "#E79CA8",
  },
  zinc: {
    background: "rgba(161, 161, 170, 0.1)",
    border: "rgba(212, 212, 216, 0.16)",
    foreground: "#BFBFC7",
  },
};

interface NavItem {
  id: SettingsSection;
  labelKey: TKey;
  icon: LucideIcon;
  tint: Tint;
}

const ITEMS: NavItem[] = [
  {
    id: "general",
    labelKey: "settings.nav.general",
    icon: Settings2,
    tint: TINTS.violet,
  },
  { id: "engine", labelKey: "settings.nav.engine", icon: Cpu, tint: TINTS.sky },
  {
    id: "providers",
    labelKey: "settings.nav.providers",
    icon: Cloud,
    tint: TINTS.emerald,
  },
  {
    id: "agent",
    labelKey: "settings.nav.agent",
    icon: ShieldCheck,
    tint: TINTS.amber,
  },
  {
    id: "search",
    labelKey: "settings.nav.search",
    icon: Search,
    tint: TINTS.rose,
  },
  { id: "mcp", labelKey: "settings.nav.mcp", icon: Plug, tint: TINTS.zinc },
  {
    id: "skills",
    labelKey: "settings.nav.skills",
    icon: Sparkles,
    tint: TINTS.violet,
  },
  {
    id: "about",
    labelKey: "settings.nav.about",
    icon: Info,
    tint: TINTS.zinc,
  },
];

export function SettingsNav({
  value,
  onChange,
}: {
  value: SettingsSection;
  onChange: (section: SettingsSection) => void;
}) {
  const t = useT();
  const reduced = useReducedMotion();
  const updateAvailable = useUpdates((state) => state.result?.available);

  return (
    <nav
      aria-label={t("settings.title")}
      className="flex w-[230px] shrink-0 flex-col border-r border-line bg-surface-1/40"
    >
      <div className="px-5 pb-2.5 pt-5 text-[13px] font-medium tracking-[-0.01em] text-ink">
        {t("settings.title")}
      </div>
      <div className="flex flex-col gap-0.5 px-2.5 pb-4">
        {ITEMS.map((item) => {
          const active = value === item.id;
          const Icon = item.icon;
          return (
            <button
              key={item.id}
              type="button"
              aria-current={active ? "page" : undefined}
              onClick={() => onChange(item.id)}
              className={cn(
                "relative flex h-8 items-center gap-2.5 rounded-[9px] px-2 text-left text-[12px] transition-colors",
                active ? "text-ink" : "text-ink-2 hover:text-ink",
              )}
            >
              {active ? (
                <motion.span
                  layoutId="settings-nav-active"
                  transition={reduced ? { duration: 0 } : spring}
                  className="absolute inset-0 rounded-[9px] border border-line bg-surface-3"
                />
              ) : null}
              <span
                className="relative grid h-6 w-6 shrink-0 place-items-center rounded-[7px] border"
                style={{
                  backgroundColor: item.tint.background,
                  borderColor: item.tint.border,
                }}
              >
                <Icon
                  size={13}
                  strokeWidth={1.8}
                  style={{ color: item.tint.foreground }}
                />
              </span>
              <span className="relative truncate">{t(item.labelKey)}</span>
              {item.id === "about" && updateAvailable ? <span className="size-1.5 rounded-full bg-accent" /> : null}
            </button>
          );
        })}
      </div>
    </nav>
  );
}
