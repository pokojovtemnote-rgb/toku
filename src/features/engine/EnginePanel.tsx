import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ipc, isTauri, toAppError } from "@/ipc/client";
import type {
  EngineBackend,
  EngineSpecView,
  EngineStatus,
  InstallProgress,
} from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { useUi } from "@/store/ui";

const BACKEND_LABEL: Record<EngineBackend, string> = {
  cuda: "CUDA",
  vulkan: "Vulkan",
  cpu: "CPU",
  metal: "Metal",
  rocm: "ROCm",
  sycl: "SYCL",
};

const PHASE_LABEL: Record<InstallProgress["phase"], string> = {
  resolve: "Подготовка",
  download: "Скачивание",
  verify: "Проверка SHA256",
  extract: "Распаковка",
  activate: "Установка",
  done: "Готово",
  failed: "Ошибка",
};

const STATE_LABEL: Record<EngineStatus["state"], string> = {
  notInstalled: "не установлен",
  installed: "установлен",
  starting: "запуск…",
  ready: "готов",
  stopping: "остановка…",
  failed: "ошибка",
};

function gib(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} ГБ`;
  return `${Math.round(bytes / 1024 ** 2)} МБ`;
}

function engineLabel(
  backend: EngineBackend | null,
  specId: string | null,
): string {
  if (!backend) return "";
  if (backend === "cuda") {
    const version = specId?.match(/-cuda-(\d+(?:\.\d+)?)$/)?.[1];
    if (version) return `CUDA ${version}`;
  }
  return BACKEND_LABEL[backend];
}

function stateDetail(status: EngineStatus): string {
  if (status.state === "failed") return status.error ?? "Движок не запустился.";
  if (status.state === "ready") {
    const backend = engineLabel(status.backend, status.specId);
    return `${backend} · порт ${status.port ?? "—"}${status.version ? ` · ${status.version}` : ""}`;
  }
  if (status.state === "installed") {
    const backend = engineLabel(status.backend, status.specId);
    return `${backend}${status.version ? ` · ${status.version}` : ""}`;
  }
  if (status.state === "notInstalled") {
    return "Скачайте сборку llama-server под это железо.";
  }
  return status.modelId ?? "";
}

export function EnginePanel() {
  const specs = useUi((s) => s.engineSpecs);
  const status = useUi((s) => s.engineStatus);
  const progress = useUi((s) => s.engineProgress);
  const caps = useUi((s) => s.engineCaps);
  const setSpecs = useUi((s) => s.setEngineSpecs);
  const setStatus = useUi((s) => s.setEngineStatus);
  const setProgress = useUi((s) => s.setEngineProgress);
  const setCaps = useUi((s) => s.setEngineCaps);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [activeSpec, setActiveSpec] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    const [nextSpecs, nextStatus] = await Promise.all([
      ipc.engineSpecs(),
      ipc.engineStatus(),
    ]);
    setSpecs(nextSpecs);
    setStatus(nextStatus);
    if (nextStatus.state === "installed" || nextStatus.state === "ready") {
      setCaps(await ipc.engineCapabilities().catch(() => null));
    }
  }, [setCaps, setSpecs, setStatus]);

  useEffect(() => {
    if (!isTauri()) return;
    let alive = true;
    refresh().catch((cause) => {
      if (alive) setError(toAppError(cause).message);
    });
    const unlisten = listen<EngineStatus>("engine://status", (event) => {
      if (alive) setStatus(event.payload);
    });
    return () => {
      alive = false;
      unlisten.then((off) => off()).catch(() => undefined);
    };
  }, [refresh, setStatus]);

  const install = async (spec: EngineSpecView) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    setActiveSpec(spec.id);
    setProgress({
      phase: "resolve",
      asset: null,
      received: 0,
      total: 0,
      percent: 0,
      message: null,
    });
    try {
      await ipc.engineInstall(spec.id, setProgress);
      setProgress(null);
      await refresh();
    } catch (cause) {
      setError(toAppError(cause).message);
      setProgress(null);
    } finally {
      setBusy(false);
      setActiveSpec(null);
    }
  };

  const stop = async () => {
    setBusy(true);
    try {
      setStatus(await ipc.engineStop());
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setBusy(false);
    }
  };

  const installing = progress !== null && progress.phase !== "failed";
  const canStop = status.state === "ready" || status.state === "starting";

  return (
    <div data-engine-panel>
      <div className="flex items-center justify-between gap-6 border-b border-line py-3">
        <div className="min-w-0">
          <div className="text-[12.5px] text-ink">Состояние</div>
          <div className="mt-0.5 truncate text-[11.5px] text-ink-3">
            {stateDetail(status)}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-2.5">
          <span
            className={cn(
              "h-[5px] w-[5px] rounded-full",
              status.state === "ready"
                ? "bg-accent"
                : status.state === "failed"
                  ? "bg-[#DC2626]"
                  : "bg-ink-3",
            )}
          />
          <span className="font-mono text-[11px] text-ink-2">
            {STATE_LABEL[status.state]}
          </span>
          {canStop ? (
            <button
              type="button"
              onClick={stop}
              disabled={busy}
              className="h-6 rounded border border-line px-2 text-[11px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-50"
            >
              Остановить
            </button>
          ) : null}
        </div>
      </div>

      {progress ? (
        <div className="border-b border-line py-3">
          <div className="flex items-baseline justify-between gap-4">
            <span className="truncate text-[11.5px] text-ink-2">
              {PHASE_LABEL[progress.phase]}
              {progress.asset ? ` · ${progress.asset}` : ""}
            </span>
            <span className="shrink-0 font-mono text-[10.5px] text-ink-3">
              {progress.percent.toFixed(0)}%
            </span>
          </div>
          <div className="mt-2 h-[2px] overflow-hidden bg-surface-3">
            <div
              className="h-full origin-left bg-accent transition-transform duration-150 ease-linear"
              style={{ transform: `scaleX(${Math.max(0, Math.min(100, progress.percent)) / 100})` }}
            />
          </div>
          <div className="mt-1.5 font-mono text-[10.5px] text-ink-3">
            {progress.total > 0
              ? `${gib(progress.received)} из ${gib(progress.total)}`
              : (progress.message ?? "Проверяем сборку…")}
          </div>
        </div>
      ) : null}

      {error ? (
        <div className="border-b border-line py-2.5 text-[11.5px] text-[#DC2626]">
          {error}
        </div>
      ) : null}

      <div className="pt-3 text-[11px] text-ink-3">Сборки</div>
      {specs.length === 0 ? (
        <div className="border-b border-line py-3 text-[11.5px] text-ink-3">
          {isTauri()
            ? "Нет сборок для этой платформы."
            : "Установка движка доступна в приложении Toku."}
        </div>
      ) : (
        specs.map((spec) => (
          <div
            key={spec.id}
            className="flex items-center justify-between gap-4 border-b border-line py-2.5"
          >
            <div className="min-w-0">
              <div className="flex items-center gap-2">
                <span className="text-[12px] text-ink">
                  {engineLabel(spec.backend, spec.id)}
                </span>
                {spec.recommended ? (
                  <span className="rounded border border-line px-1.5 py-px text-[10px] text-ink-3">
                    рекомендуется
                  </span>
                ) : null}
                {spec.installed ? (
                  <span className="text-[10.5px] text-accent">установлен</span>
                ) : null}
              </div>
              <div className="mt-0.5 font-mono text-[10.5px] text-ink-3">
                {gib(spec.sizeBytes)}
                {spec.minDriver ? ` · драйвер ${spec.minDriver}+` : ""}
              </div>
            </div>
            <button
              type="button"
              disabled={spec.installed || installing || busy}
              onClick={() => install(spec)}
              className={cn(
                "h-6 shrink-0 rounded border px-2 text-[11px] transition-colors",
                spec.installed
                  ? "border-transparent text-ink-3"
                  : "border-line text-ink-2 hover:bg-surface-3 hover:text-ink",
                "disabled:cursor-default disabled:opacity-60",
              )}
            >
              {spec.installed ? "Готово" : activeSpec === spec.id ? "…" : "Скачать"}
            </button>
          </div>
        ))
      )}

      {caps ? (
        <div className="flex flex-wrap gap-1.5 border-b border-line py-2.5">
          {caps.nCpuMoe ? <Chip>-ncmoe</Chip> : null}
          {caps.flashAttn ? <Chip>-fa</Chip> : null}
          {caps.fit ? <Chip>-fit</Chip> : null}
          {caps.jinja ? <Chip>--jinja</Chip> : null}
          {caps.kvQ80 ? <Chip>KV q8_0</Chip> : null}
          <Chip>{caps.version}</Chip>
        </div>
      ) : null}
    </div>
  );
}

function Chip({ children }: { children: React.ReactNode }) {
  return (
    <span className="rounded border border-line bg-surface-1 px-1.5 py-0.5 font-mono text-[10px] text-ink-3">
      {children}
    </span>
  );
}
