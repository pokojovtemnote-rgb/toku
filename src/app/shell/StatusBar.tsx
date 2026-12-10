import { useI18n, useT } from "@/i18n";
import { APP_VERSION } from "@/lib/appVersion";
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
  const t = useT();
  const { locale } = useI18n();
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
      ? t("shell.unified")
      : gpu?.totalBytes
        ? `${(gpu.totalBytes / 1024 ** 3).toFixed(1)} ${t("common.gb")}`
        : "—";

  const engineText =
    engineProgress && engineProgress.phase !== "failed"
      ? t("shell.engineProgress", { percent: Math.round(engineProgress.percent) })
      : engine.state === "ready"
        ? t("shell.enginePort", { port: engine.port ?? "—" })
        : engine.state === "installed"
          ? t("shell.engineInstalled")
          : engine.state === "starting"
            ? t("shell.engineStarting")
            : engine.state === "stopping"
              ? t("shell.stopping")
              : engine.state === "failed"
                ? t("shell.engineFailed")
                : t("shell.engineIdle");

  return (
    <footer className="flex h-[26px] shrink-0 items-center justify-between border-t border-line bg-surface-1 px-3 text-[11px] text-ink-3">
      <div className="flex min-w-0 items-center gap-1.5">
        <span>{t("shell.context")}</span>
        <span className="font-mono text-[10.5px] text-ink-2">
          {ctxLimit === null ? t("common.auto") : ctxLimit.toLocaleString(locale)}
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
        <span className="max-w-[190px] truncate">
          {t("common.gpu")} {gpuLabel}
        </span>
        <span className="h-3 w-px bg-line" />
        <span>
          {t("common.vram")} {vram}
        </span>
        <span className="h-3 w-px bg-line" />
        <span>
          {speed
            ? `${speed.toFixed(1)} ${t("common.tokensPerSecond")}`
            : `— ${t("common.tokensPerSecond")}`}
        </span>
        <span className="mx-1 h-3 w-px bg-line" />
        <span className="text-ink-3">v{APP_VERSION}</span>
      </div>
    </footer>
  );
}
