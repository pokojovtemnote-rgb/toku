import { useEffect, useState } from "react";
import { ipc } from "@/ipc/client";
import type { ResourceSnapshot } from "@/ipc/contracts";
import { motion } from "framer-motion";
import { Copy, X } from "lucide-react";
import { formatBytes } from "@/app/models/format";
import { useModelName } from "@/app/models/useModelName";
import { IconButton } from "@/components/IconButton";
import { useI18n, useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";
import { useUi } from "@/store/ui";

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex h-6 min-w-0 items-center justify-between gap-3 pr-1.5">
      <span className="min-w-0 truncate text-[11.5px] text-ink-3">{label}</span>
      <span className="min-w-0 truncate text-right font-mono text-[11px] tabular-nums text-ink-2">
        {value}
      </span>
    </div>
  );
}

function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="mt-3 border-t border-line pt-3">
      <h2 className="text-[11px] font-medium text-ink-3">{title}</h2>
      <div className="mt-1.5">{children}</div>
    </section>
  );
}

function Meter({
  label,
  used,
  total,
  format = formatBytes,
}: {
  label: string;
  used: number | null;
  total: number | null;
  format?: (bytes: number) => string;
}) {
  const percent =
    used !== null && total !== null && total > 0
      ? Math.min(100, Math.max(0, (used / total) * 100))
      : 0;
  return (
    <div className="py-1">
      <div className="flex min-w-0 items-center justify-between gap-3 pr-1.5">
        <span className="text-[11.5px] text-ink-3">{label}</span>
        <span className="min-w-0 truncate font-mono text-[10.5px] tabular-nums text-ink-2">
          {used === null ? "—" : format(used)}
          {total === null ? null : " / " + format(total)}
        </span>
      </div>
      <div className="mt-1 h-[2px] overflow-hidden bg-surface-3">
        <div
          className="h-full bg-accent transition-[width] duration-300"
          style={{ width: `${percent}%` }}
        />
      </div>
    </div>
  );
}

function Sparkline({ samples }: { samples: number[] }) {
  const t = useT();
  const width = 248;
  const height = 40;
  if (samples.length < 2) {
    return (
      <div className="flex h-10 items-center justify-center rounded-sm border border-line bg-surface-2/40">
        <span className="text-[10px] text-ink-3">{t("shell.speedPlaceholder")}</span>
      </div>
    );
  }
  const max = Math.max(...samples, 1);
  const step = width / (samples.length - 1);
  const points = samples
    .map((value, index) => `${(index * step).toFixed(1)},${(height - (value / max) * (height - 4) - 2).toFixed(1)}`)
    .join(" ");
  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      className="h-10 w-full"
      role="img"
      aria-label={t("shell.generationSpeed")}
    >
      <line x1="0" y1={height - 1} x2={width} y2={height - 1} stroke="rgba(255,255,255,0.07)" />
      <line x1="0" y1={height / 2} x2={width} y2={height / 2} stroke="rgba(255,255,255,0.04)" />
      <polyline
        points={points}
        fill="none"
        stroke="#8B5CF6"
        strokeWidth="1.4"
        strokeLinejoin="round"
        strokeLinecap="round"
      />
    </svg>
  );
}

export function TelemetryDock() {
  const t = useT();
  const { locale } = useI18n();
  const open = useUi((s) => s.telemetryOpen);
  const setOpen = useUi((s) => s.setTelemetryOpen);
  const settings = useUi((s) => s.settings);
  const name = useModelName();
  const target = useUi((s) => s.activeTarget);
  const engine = useUi((s) => s.engineStatus);
  const hardware = useUi((s) => s.hardware);
  const streaming = useUi((s) => s.streaming);
  const metrics = useUi((s) => s.metrics);
  const [copied, setCopied] = useState(false);
  const [resources, setResources] = useState<ResourceSnapshot | null>(null);

  useEffect(() => {
    if (!open) return;
    let active = true;
    let timer: number | undefined;
    const sample = async () => {
      const result = await ipc.resourceSnapshot().catch(() => null);
      if (!active) return;
      setResources(result);
      timer = window.setTimeout(sample, 1000);
    };
    void sample();
    return () => {
      active = false;
      window.clearTimeout(timer);
      setResources(null);
    };
  }, [open]);

  const liveSpeed = streaming?.tokPerSec ?? metrics.tokPerSec;
  const liveTtft = streaming?.firstTokenAtMs
    ? streaming.firstTokenAtMs - streaming.startedAtMs
    : metrics.ttftMs;
  const samples = metrics.samples;
  const plan = engine.memoryPlan;
  const adapterId = plan?.deviceId ?? hardware?.gpus[0]?.id;
  const gpu = resources?.adapters.find((adapter) => adapter.id === adapterId)
    ?? (adapterId ? null : resources?.adapters[0]);
  const ctx = plan?.ctx ?? settings.ctxLimit;
  const formatMiB = (bytes: number) => Math.round(bytes / 2 ** 20).toLocaleString(locale) + " MiB";

  return (
    <motion.aside
      initial={false}
      data-dock
      animate={{ width: open ? 280 : 0 }}
      transition={spring}
      aria-hidden={!open}
      inert={!open}
      aria-label={t("shell.telemetry")}
      className="shrink-0 overflow-hidden border-l border-line bg-surface-1"
    >
      <div className="flex h-full w-[280px] flex-col">
        <div className="flex h-11 shrink-0 items-center justify-between border-b border-line px-4">
          <span className="text-[12px] text-ink">{t("shell.telemetry")}</span>
          <IconButton
            label={t("shell.closeTelemetry")}
            onClick={() => setOpen(false)}
            className="h-6 w-6"
          >
            <X size={14} strokeWidth={1.8} />
          </IconButton>
        </div>

        <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overflow-x-hidden px-4 pb-4">
          <div className="flex items-center gap-2 py-2.5">
            <span
              className={cn(
                "h-1.5 w-1.5 shrink-0 rounded-full",
                name ? "bg-accent" : "bg-ink-3",
              )}
            />
            <div className="min-w-0">
              <div className="truncate text-[12px] text-ink">
                {name ?? t("shell.noModel")}
              </div>
              <div className="truncate text-[10.5px] text-ink-3">
                {target?.kind === "provider"
                  ? t("shell.externalApiProvider", { provider: target.providerName })
                  : engine.state === "ready"
                    ? t("shell.localEnginePort", { port: engine.port ?? "—" })
                    : t("shell.localModel")}
              </div>
            </div>
          </div>

          {engine.state === "ready" && engine.port ? (
            <div className="mb-2 flex min-w-0 items-center gap-2 rounded border border-line bg-surface-2/50 px-2 py-1">
              <code className="min-w-0 flex-1 truncate font-mono text-[10px] text-ink-2">
                http://127.0.0.1:{engine.port}/v1
              </code>
              <IconButton
                label={copied ? t("common.copied") : t("shell.copyApiUrl")}
                onClick={async () => {
                  await navigator.clipboard.writeText(
                    `http://127.0.0.1:${engine.port}/v1`,
                  );
                  setCopied(true);
                  window.setTimeout(() => setCopied(false), 1400);
                }}
                className="h-5 w-5"
              >
                <Copy size={11} />
              </IconButton>
            </div>
          ) : null}

          <Section title={t("shell.speed")}>
            <div className="flex items-baseline gap-1.5 px-0.5 pb-1">
              <span className="font-mono text-[24px] leading-none tabular-nums text-ink">
                {liveSpeed ? liveSpeed.toFixed(1) : "—"}
              </span>
              <span className="text-[10.5px] text-ink-3">
                {t("common.tokensPerSecond")}
              </span>
              {streaming ? (
                <span className="ml-auto flex items-center gap-1 text-[9.5px] text-ink-3">
                  <motion.span
                    animate={{ opacity: [0.3, 1, 0.3] }}
                    transition={{ duration: 1.2, repeat: Infinity }}
                    className="h-1 w-1 rounded-full bg-accent"
                  />
                  {t("shell.live")}
                </span>
              ) : null}
            </div>
            <Sparkline samples={samples} />
            <Row
              label={t("shell.firstToken")}
              value={
                liveTtft
                  ? `${Math.round(liveTtft)} ${t("common.millisecondsShort")}`
                  : `— ${t("common.millisecondsShort")}`
              }
            />
            <Row
              label={t("shell.tokens")}
              value={
                metrics.promptTokens || metrics.completionTokens
                  ? `${metrics.promptTokens} → ${metrics.completionTokens}`
                  : "—"
              }
            />
          </Section>

          <Section title={t("shell.resources")}>
            <Meter
              label={t("shell.adapterDedicated")}
              used={gpu?.dedicatedUsedBytes ?? null}
              total={gpu?.dedicatedTotalBytes ?? null}
              format={formatMiB}
            />
            <Meter
              label={t("shell.adapterShared")}
              used={gpu?.sharedUsedBytes ?? null}
              total={gpu?.sharedTotalBytes ?? null}
              format={formatMiB}
            />
            <Meter
              label={t("common.ram")}
              used={resources?.ramUsedBytes ?? null}
              total={resources?.ramTotalBytes ?? null}
            />
          </Section>

          <Section title={t("shell.launch")}>
            {plan ? (
              <>
                <Row label={t("shell.planVram")} value={formatBytes(plan.requiredVramBytes)} />
                <Row label={t("shell.planRam")} value={formatBytes(plan.requiredRamBytes)} />
              </>
            ) : null}
            <Row
              label={t("shell.backend")}
              value={
                engine.backend
                  ? engine.backend.toUpperCase()
                  : (settings.preferredBackend ?? t("common.auto"))
              }
            />
            <Row
              label={t("shell.context")}
              value={
                ctx === null
                  ? t("common.auto")
                  : ctx.toLocaleString(locale)
              }
            />
            <Row
              label={t("shell.port")}
              value={engine.port ? String(engine.port) : "—"}
            />
          </Section>

          <p className="mt-auto pt-4 text-[10.5px] leading-relaxed text-ink-3">
            {streaming
              ? t("shell.telemetryLive")
              : samples.length > 0
                ? t("shell.telemetryLast")
                : t("shell.telemetryIdle")}
          </p>
        </div>
      </div>
    </motion.aside>
  );
}
