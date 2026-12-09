import { useUi } from "@/store/ui";
import { cn } from "@/lib/cn";

function shortGpu(name: string): string {
  return name
    .replace(/^NVIDIA\s+/i, "")
    .replace(/^GeForce\s+/i, "")
    .replace(/^AMD\s+/i, "")
    .replace(/^Radeon\(TM\)\s+/i, "")
    .replace(/^Radeon\s+/i, "")
    .replace(/^Intel\s+/i, "")
    .replace(/\s+Laptop GPU$/i, "")
    .replace(/\s+Laptop$/i, "")
    .replace(/\s+GPU$/i, "")
    .trim();
}

export function StatusBar() {
  const ctxLimit = useUi((s) => s.settings.ctxLimit);
  const hardware = useUi((s) => s.hardware);
  const engine = useUi((s) => s.engineStatus);
  const engineProgress = useUi((s) => s.engineProgress);
  const streaming = useUi((s) => s.streaming);
  const metrics = useUi((s) => s.metrics);
  const speed = streaming?.tokPerSec ?? metrics.tokPerSec;

  const gpu = hardware?.gpus[0] ?? null;
  const gpuLabel = gpu ? shortGpu(gpu.name) : "—";
  const vram =
    gpu?.memoryKind === "unified"
      ? "unified"
      : gpu?.totalBytes
        ? `${(gpu.totalBytes / 1024 ** 3).toFixed(1)} ГБ`
        : "—";

  const engineText =
    engineProgress && engineProgress.phase !== "failed"
      ? `Движок ${Math.round(engineProgress.percent)}%`
      : engine.state === "ready"
        ? `Движок :${engine.port ?? "—"}`
        : engine.state === "installed"
          ? "Движок установлен"
          : engine.state === "starting"
            ? "Запуск движка…"
            : engine.state === "stopping"
              ? "Остановка…"
              : engine.state === "failed"
                ? "Движок: ошибка"
                : "Движок —";

  return (
    <footer className="flex h-[26px] shrink-0 items-center justify-between border-t border-line bg-surface-1 px-3 text-[11px] text-ink-3">
      <div className="flex min-w-0 items-center gap-1.5">
        <span>Контекст</span>
        <span className="font-mono text-[10.5px] text-ink-2">
          {ctxLimit === null ? "Авто" : ctxLimit.toLocaleString("ru-RU")}
        </span>
        <span className="mx-1 h-3 w-px bg-line" />
        <span
          className={cn(
            "h-[5px] w-[5px] rounded-full",
            engine.state === "ready"
              ? "bg-accent"
              : engineProgress && engineProgress.phase !== "failed"
                ? "bg-accent"
                : engine.state === "failed"
                  ? "bg-[#DC2626]"
                  : "bg-ink-3",
          )}
        />
        <span className="max-w-[190px] truncate">{engineText}</span>
      </div>

      <div className="flex shrink-0 items-center gap-2 font-mono text-[10.5px]">
        <span className="max-w-[190px] truncate">GPU {gpuLabel}</span>
        <span className="h-3 w-px bg-line" />
        <span>VRAM {vram}</span>
        <span className="h-3 w-px bg-line" />
        <span>{speed ? `${speed.toFixed(1)} tok/s` : "— tok/s"}</span>
        <span className="mx-1 h-3 w-px bg-line" />
        <span className="text-ink-3">v0.1.0</span>
      </div>
    </footer>
  );
}
