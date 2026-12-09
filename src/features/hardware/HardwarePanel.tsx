import type { HardwareReport, MemoryKind, ProbeState } from "@/ipc/contracts";
import { useT, tr } from "@/i18n";
import type { ShellKey } from "@/i18n/shell";

const MEMORY_KIND: Record<MemoryKind, ShellKey> = {
  dedicated: "hardware.memory.dedicated",
  unified: "hardware.memory.unified",
  shared: "hardware.memory.shared",
};

const PROBE_STATE: Record<ProbeState, ShellKey> = {
  verified: "hardware.probe.verified",
  partial: "hardware.probe.partial",
  unknown: "hardware.probe.unknown",
};

const CONFIDENCE: Record<HardwareReport["confidence"], ShellKey> = {
  high: "hardware.confidence.high",
  medium: "hardware.confidence.medium",
  low: "hardware.confidence.low",
};

function formatBytes(bytes: number | null): string {
  if (bytes === null) return "—";
  return `${(bytes / 1024 ** 3).toFixed(1)} ${tr("common.gb")}`;
}

function Flags({ flags }: { flags: string[] }) {
  if (flags.length === 0) return null;
  return (
    <div className="mt-2 flex flex-wrap gap-1">
      {flags.map((flag) => (
        <span
          key={flag}
          className="rounded border border-line bg-surface-2 px-1.5 py-px font-mono text-[10px] leading-4 text-ink-2"
        >
          {flag}
        </span>
      ))}
    </div>
  );
}

function Block({
  title,
  meta,
  children,
}: {
  title: string;
  meta: string;
  children: React.ReactNode;
}) {
  return (
    <div className="border-b border-line py-3">
      <div className="flex items-baseline justify-between gap-6">
        <span className="text-[12.5px] text-ink">{title}</span>
        <span className="text-right font-mono text-[11px] text-ink-2">
          {meta}
        </span>
      </div>
      {children}
    </div>
  );
}

export function HardwarePanel({ report }: { report: HardwareReport | null }) {
  const t = useT();

  if (!report) {
    return (
      <div className="border-b border-line py-3 text-[11.5px] text-ink-3">
        {t("hardware.desktopOnly")}
      </div>
    );
  }

  return (
    <div data-hardware-panel>
      <Block
        title={t("hardware.processor")}
        meta={t("hardware.cpuMeta", {
          cores: report.cpuPhysicalCores,
          threads: report.cpuLogicalCores,
        })}
      >
        <div className="mt-1 text-[11.5px] text-ink-3">{report.cpuName}</div>
        <Flags flags={report.cpuFlags} />
      </Block>

      <Block
        title={t("hardware.memory")}
        meta={t("hardware.total", { size: formatBytes(report.ramTotalBytes) })}
      >
        <div className="mt-1 text-[11.5px] text-ink-3">
          {t("hardware.free", { size: formatBytes(report.ramAvailableBytes) })}
        </div>
      </Block>

      {report.gpus.length === 0 ? (
        <Block title={t("hardware.graphics")} meta={t("common.cpu")}>
          <div className="mt-1 text-[11.5px] text-ink-3">
            {t("hardware.noGpu")}
          </div>
        </Block>
      ) : (
        report.gpus.map((gpu) => (
          <Block
            key={gpu.id}
            title={gpu.name}
            meta={
              gpu.discrete
                ? formatBytes(gpu.totalBytes)
                : gpu.memoryKind === "unified"
                  ? t("hardware.memory.unified")
                  : t("hardware.integrated")
            }
          >
            <div className="mt-1 flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
              <span className="text-[11.5px] text-ink-3">
                {t(MEMORY_KIND[gpu.memoryKind])}
                {gpu.memoryKind === "dedicated" && gpu.freeBytes !== null
                  ? ` · ${t("hardware.free", { size: formatBytes(gpu.freeBytes) })}`
                  : ""}
                {` · ${t(PROBE_STATE[gpu.probeState])}`}
              </span>
              <div className="flex flex-wrap gap-1">
                {gpu.backends.map((backend) => (
                  <span
                    key={backend}
                    className="rounded border border-line bg-surface-2 px-1.5 py-px font-mono text-[10px] leading-4 text-ink-2"
                  >
                    {backend}
                  </span>
                ))}
              </div>
            </div>
            {gpu.driverVersion ? (
              <div className="mt-1 font-mono text-[10px] text-ink-3">
                {t("hardware.driver", { version: gpu.driverVersion })}
              </div>
            ) : null}
          </Block>
        ))
      )}

      <div className="flex items-center justify-between gap-6 py-3 text-[11px] text-ink-3">
        <span>{t("hardware.detectedViaDrivers")}</span>
        <span className="font-mono">
          {report.os} · {report.arch} · {t(CONFIDENCE[report.confidence])}
        </span>
      </div>
    </div>
  );
}
