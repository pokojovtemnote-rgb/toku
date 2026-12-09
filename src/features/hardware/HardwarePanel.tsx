import type { HardwareReport, MemoryKind, ProbeState } from "@/ipc/contracts";

const MEMORY_KIND: Record<MemoryKind, string> = {
  dedicated: "выделенная",
  unified: "объединённая",
  shared: "общая",
};

const PROBE_STATE: Record<ProbeState, string> = {
  verified: "подтверждено",
  partial: "частично",
  unknown: "нет данных",
};

const CONFIDENCE: Record<HardwareReport["confidence"], string> = {
  high: "высокая",
  medium: "средняя",
  low: "низкая",
};

function formatBytes(bytes: number | null): string {
  if (bytes === null) return "—";
  return `${(bytes / 1024 ** 3).toFixed(1)} ГБ`;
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
  if (!report) {
    return (
      <div className="border-b border-line py-3 text-[11.5px] text-ink-3">
        Определение железа работает в приложении Toku.
      </div>
    );
  }

  return (
    <div data-hardware-panel>
      <Block
        title="Процессор"
        meta={`${report.cpuPhysicalCores} ядер · ${report.cpuLogicalCores} потоков`}
      >
        <div className="mt-1 text-[11.5px] text-ink-3">{report.cpuName}</div>
        <Flags flags={report.cpuFlags} />
      </Block>

      <Block
        title="Память"
        meta={`${formatBytes(report.ramTotalBytes)} всего`}
      >
        <div className="mt-1 text-[11.5px] text-ink-3">
          {formatBytes(report.ramAvailableBytes)} свободно
        </div>
      </Block>

      {report.gpus.length === 0 ? (
        <Block title="Графика" meta="CPU">
          <div className="mt-1 text-[11.5px] text-ink-3">
            Дискретная видеокарта не найдена. Модели пойдут через процессор.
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
                  ? "объединённая"
                  : "интегрированная"
            }
          >
            <div className="mt-1 flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
              <span className="text-[11.5px] text-ink-3">
                {MEMORY_KIND[gpu.memoryKind]}
                {gpu.memoryKind === "dedicated" && gpu.freeBytes !== null
                  ? ` · ${formatBytes(gpu.freeBytes)} свободно`
                  : ""}
                {` · ${PROBE_STATE[gpu.probeState]}`}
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
                драйвер {gpu.driverVersion}
              </div>
            ) : null}
          </Block>
        ))
      )}

      <div className="flex items-center justify-between gap-6 py-3 text-[11px] text-ink-3">
        <span>Определено через системные драйверы</span>
        <span className="font-mono">
          {report.os} · {report.arch} · {CONFIDENCE[report.confidence]}
        </span>
      </div>
    </div>
  );
}
