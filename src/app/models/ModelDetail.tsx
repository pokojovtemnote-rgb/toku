import { useConfirm } from "@/components/ConfirmProvider";
import { startModel } from "@/lib/startModel";
import { useEffect, useState } from "react";
import { AlertCircle, Play, Square } from "lucide-react";
import { useT } from "@/i18n";
import { localizePlanReason } from "@/i18n/backend";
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
  const t = useT();
  const confirm = useConfirm();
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
    const timer = window.setTimeout(() => {
      if (alive) setError(t("models.planTimeout"));
    }, 12000);
    ipc
      .modelPlan(model.id)
      .then((next) => {
        window.clearTimeout(timer);
        if (alive) setPlan(next);
      })
      .catch((cause) => {
        window.clearTimeout(timer);
        if (alive) setError(toAppError(cause).message);
      });
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [model.id, t]);

  const isRunning = engine.state === "ready" && engine.modelId === model.id;

  const launch = async () => {
    setBusy(true);
    setError(null);
    try {
      const status = await startModel(model.id, confirm);
      if (!status) return;
      setEngineStatus(status);
    } catch (cause) {
      const failure = toAppError(cause);
      setError(
        failure.code === "engine_busy"
          ? `${failure.message} ${t("models.errEngineBusyHint")}`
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
              <span>{t("models.parts", { n: meta.splitCount })}</span>
            </>
          ) : null}
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={isRunning ? stop : launch}
            disabled={busy || model.status === "unavailable" || engine.state === "starting" || engine.state === "stopping"}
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
            {isRunning
              ? t("models.stop")
              : plan?.force
                ? t("models.launchAnyway")
                : t("models.launch")}
          </button>
          <button
            type="button"
            onClick={() => setConfirmOpen(true)}
            disabled={busy || isRunning}
            className="h-7 rounded border border-line px-2 text-[11px] text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-40"
          >
            {t("common.delete")}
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
          {t("models.launchPlan")}
        </div>
        {plan ? (
          <div className="mt-1.5">
            <Row label={t("models.row.backend")} value={plan.backend.toUpperCase()} />
            <Row label="-ngl" value={String(plan.nGpuLayers)} />
            {plan.nCpuMoe !== null ? (
              <Row label="-ncmoe" value={String(plan.nCpuMoe)} />
            ) : null}
            <Row label={t("models.row.context")} value={String(plan.ctx)} />
            <Row label="KV" value={`${plan.kvTypeK} / ${plan.kvTypeV}`} />
            <Row label="Batch" value={`${plan.batch} / ${plan.uBatch}`} />
            <Row label={t("common.vram")} value={formatBytes(plan.requiredVramBytes)} />
            <Row label={t("common.ram")} value={formatBytes(plan.requiredRamBytes)} />
            {plan.speedRange ? (
              <Row
                label={t("models.row.speed")}
                value={`${Math.round(plan.speedRange.minTokS)}–${Math.round(
                  plan.speedRange.maxTokS,
                )} ${t("common.tokensPerSecond")}`}
              />
            ) : null}
            {plan.provisional ? (
              <div className="pt-2 text-[10.5px] text-ink-3">
                {t("models.planProvisional")}
              </div>
            ) : null}
            {plan.force ? (
              <div className="mt-2 rounded-md border border-[#F59E0B]/30 bg-[#F59E0B]/10 px-2.5 py-2 text-[10.5px] leading-relaxed text-[#FBBF24]">
                {t("models.forceWarning")}
              </div>
            ) : null}
            {plan.reasons.length > 0 ? (
              <ul className="mt-2 space-y-1">
                {plan.reasons.map((reason) => (
                  <li
                    key={reason.code}
                    className="text-[10.5px] leading-relaxed text-ink-3"
                  >
                    {localizePlanReason(reason)}
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : (
          <div className="mt-1.5 text-[11px] text-ink-3">
            {t("models.planLoading")}
          </div>
        )}

        <div className="mt-5 text-[10.5px] uppercase tracking-[0.08em] text-ink-3">
          {t("models.fileSection")}
        </div>
        <div className="mt-1.5">
          <Row label={t("models.row.layers")} value={String(meta.blockCount)} />
          <Row
            label={t("models.row.heads")}
            value={`${meta.headCount} / KV ${meta.headCountKv}`}
          />
          <Row
            label={t("models.row.embedding")}
            value={String(meta.embeddingLength)}
          />
          <Row
            label={t("models.row.modelContext")}
            value={meta.contextLength ? String(meta.contextLength) : "—"}
          />
          <Row
            label={t("models.row.kind")}
            value={
              meta.kind === "moe" ? t("models.kind.moe") : t("models.kind.dense")
            }
          />
          {meta.kind === "moe" ? (
            <Row
              label={t("models.row.experts")}
              value={t("models.expertsValue", {
                used: meta.expertUsedCount,
                total: meta.expertCount,
              })}
            />
          ) : null}
          <Row label={t("models.row.tensors")} value={String(meta.tensorCount)} />
          <Row
            label="mmproj"
            value={model.mmprojPath ? t("models.mmprojAttached") : t("common.none")}
            mono={false}
          />
          <div className="border-b border-line py-2">
            <div className="text-[11px] text-ink-3">{t("common.path")}</div>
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
