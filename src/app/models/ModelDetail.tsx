import { useEffect, useState } from "react";
import { AlertCircle, Play, Square } from "lucide-react";
import { ipc, toAppError } from "@/ipc/client";
import type { LaunchPlan, LocalModel } from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { useUi } from "@/store/ui";
import { displayName, displayPath, formatBytes } from "./format";
import { DeleteModelDialog } from "./DeleteModelDialog";

function Row({
  label,
  value,
  mono = true,
}: {
  label: string;
  value: string;
  mono?: boolean;
}) {
  return (
    <div className="flex min-w-0 items-center justify-between gap-3 border-b border-line py-1.5">
      <span className="shrink-0 text-[11px] text-ink-3">{label}</span>
      <span
        className={cn(
          "min-w-0 truncate text-right text-[11px] text-ink-2",
          mono && "font-mono",
        )}
        title={value}
      >
        {value}
      </span>
    </div>
  );
}

export function ModelDetail({
  model,
  onDeleted,
}: {
  model: LocalModel;
  onDeleted: () => void;
}) {
  const engine = useUi((s) => s.engineStatus);
  const setEngineStatus = useUi((s) => s.setEngineStatus);
  const [plan, setPlan] = useState<LaunchPlan | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirmOpen, setConfirmOpen] = useState(false);

  useEffect(() => {
    let alive = true;
    setPlan(null);
    setError(null);
    ipc
      .modelPlan(model.id)
      .then((next) => {
        if (alive) setPlan(next);
      })
      .catch((cause) => {
        if (alive) setError(toAppError(cause).message);
      });
    return () => {
      alive = false;
    };
  }, [model.id]);

  const isRunning = engine.state === "ready" && engine.modelId === model.id;

  const launch = async () => {
    setBusy(true);
    setError(null);
    try {
      setEngineStatus(await ipc.engineStart(model.id));
    } catch (cause) {
      const failure = toAppError(cause);
      setError(
        failure.code === "engine_busy"
          ? `${failure.message} Остановите текущий движок.`
          : failure.message,
      );
    } finally {
      setBusy(false);
    }
  };

  const stop = async () => {
    setBusy(true);
    try {
      setEngineStatus(await ipc.engineStop());
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setBusy(false);
    }
  };

  const meta = model.metadata;

  return (
    <div className="flex h-full flex-col">
      <DeleteModelDialog
        model={model}
        open={confirmOpen}
        onClose={() => setConfirmOpen(false)}
        onDeleted={onDeleted}
      />
      <div className="border-b border-line px-4 py-3">
        <div className="truncate text-[12.5px] text-ink" title={model.name}>
          {displayName(model.name)}
        </div>
        <div className="mt-0.5 flex items-center gap-1.5 text-[10.5px] text-ink-3">
          <span className="font-mono">
            {meta.architecture} · {model.quantization ?? "GGUF"}
          </span>
          <span>·</span>
          <span>{formatBytes(model.sizeBytes)}</span>
          {meta.splitCount && meta.splitCount > 1 ? (
            <>
              <span>·</span>
              <span>{meta.splitCount} части</span>
            </>
          ) : null}
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={isRunning ? stop : launch}
            disabled={busy || engine.state === "starting" || engine.state === "stopping"}
            className={cn(
              "flex h-7 items-center gap-1.5 rounded px-2.5 text-[11.5px] transition-colors disabled:opacity-50",
              isRunning
                ? "border border-line text-ink-2 hover:bg-surface-3 hover:text-ink"
                : "bg-accent text-white hover:bg-accent-hover",
            )}
          >
            {isRunning ? (
              <Square size={10} strokeWidth={2.4} />
            ) : (
              <Play size={11} strokeWidth={2.2} />
            )}
            {isRunning ? "Остановить" : "Запустить"}
          </button>
          <button
            type="button"
            onClick={() => setConfirmOpen(true)}
            disabled={busy || isRunning}
            className="h-7 rounded border border-line px-2 text-[11px] text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-40"
          >
            Удалить
          </button>
          {engine.state === "ready" && engine.port ? (
            <span className="ml-auto font-mono text-[10.5px] text-ink-3">
              :{engine.port}
            </span>
          ) : null}
        </div>

        {error ? (
          <div className="mt-3 flex items-start gap-2 text-[11.5px] leading-relaxed text-[#DC2626]">
            <AlertCircle size={13} strokeWidth={1.8} className="mt-0.5 shrink-0" />
            <span>{error}</span>
          </div>
        ) : null}

        <div className="mt-5 text-[10.5px] uppercase tracking-[0.08em] text-ink-3">
          План запуска
        </div>
        {plan ? (
          <div className="mt-1.5">
            <Row label="Бэкенд" value={plan.backend.toUpperCase()} />
            <Row label="-ngl" value={String(plan.nGpuLayers)} />
            {plan.nCpuMoe !== null ? (
              <Row label="-ncmoe" value={String(plan.nCpuMoe)} />
            ) : null}
            <Row label="Контекст" value={String(plan.ctx)} />
            <Row label="KV" value={`${plan.kvTypeK} / ${plan.kvTypeV}`} />
            <Row label="Batch" value={`${plan.batch} / ${plan.uBatch}`} />
            <Row label="VRAM" value={formatBytes(plan.requiredVramBytes)} />
            <Row label="RAM" value={formatBytes(plan.requiredRamBytes)} />
            {plan.speedRange ? (
              <Row
                label="Скорость"
                value={`${Math.round(plan.speedRange.minTokS)}–${Math.round(
                  plan.speedRange.maxTokS,
                )} tok/s`}
              />
            ) : null}
            {plan.provisional ? (
              <div className="pt-2 text-[10.5px] text-ink-3">
                Профиль предварительный: возможности движка не подтверждены.
              </div>
            ) : null}
            {plan.reasons.length > 0 ? (
              <ul className="mt-2 space-y-1">
                {plan.reasons.map((reason) => (
                  <li
                    key={reason}
                    className="text-[10.5px] leading-relaxed text-ink-3"
                  >
                    {reason}
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : (
          <div className="mt-1.5 text-[11px] text-ink-3">Считаем профиль…</div>
        )}

        <div className="mt-5 text-[10.5px] uppercase tracking-[0.08em] text-ink-3">
          Файл
        </div>
        <div className="mt-1.5">
          <Row label="Слои" value={String(meta.blockCount)} />
          <Row
            label="Головы"
            value={`${meta.headCount} / KV ${meta.headCountKv}`}
          />
          <Row label="Embedding" value={String(meta.embeddingLength)} />
          <Row
            label="Контекст модели"
            value={meta.contextLength ? String(meta.contextLength) : "—"}
          />
          <Row label="Тип" value={meta.kind === "moe" ? "MoE" : "Dense"} />
          {meta.kind === "moe" ? (
            <Row
              label="Эксперты"
              value={`${meta.expertUsedCount} из ${meta.expertCount}`}
            />
          ) : null}
          <Row label="Тензоры" value={String(meta.tensorCount)} />
          <Row
            label="mmproj"
            value={model.mmprojPath ? "подключён" : "нет"}
            mono={false}
          />
          <div className="border-b border-line py-2">
            <div className="text-[11px] text-ink-3">Путь</div>
            <div
              className="mt-0.5 break-all font-mono text-[10px] leading-relaxed text-ink-3"
              title={displayPath(model.path)}
            >
              {displayPath(model.path)}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
