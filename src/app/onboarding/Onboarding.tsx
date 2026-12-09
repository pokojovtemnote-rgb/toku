import { useCallback, useEffect, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { open } from "@tauri-apps/plugin-dialog";
import { ArrowRight, AlertTriangle, Check, FolderOpen, Loader2 } from "lucide-react";
import { CompanionSlot } from "@/components/CompanionSlot";
import { ipc, isTauri, toAppError } from "@/ipc/client";
import type {
  DownloadProgress,
  EngineSpecView,
  RecommendedModel,
} from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";
import { useT } from "@/i18n";
import type { ModelsKey } from "@/i18n/models";
import type { OnboardingKey } from "@/i18n/onboarding";
import { useUi } from "@/store/ui";
import { formatBytes, quantGroups } from "@/app/models/format";
import { isLowQuantModel } from "@/app/models/HfDetail";
import { ModelBrandIcon } from "@/app/models/ModelBrandIcon";
import { TokuIntro } from "./TokuIntro";

const RECOMMENDED_TEXT: Record<string, { name: ModelsKey; reason: ModelsKey }> = {
  "qwen/qwen3-8b-gguf": {
    name: "models.recommended.qwen3_8b.name",
    reason: "models.recommended.qwen3_8b.reason",
  },
  "qwen/qwen3-4b-gguf": {
    name: "models.recommended.qwen3.name",
    reason: "models.recommended.qwen3.reason",
  },
  "unsloth/qwen3-vl-4b-instruct-gguf": {
    name: "models.recommended.qwen3vl.name",
    reason: "models.recommended.qwen3vl.reason",
  },
  "qwen/qwen2.5-coder-7b-instruct-gguf": {
    name: "models.recommended.qwen25Coder.name",
    reason: "models.recommended.qwen25Coder.reason",
  },
  "unsloth/qwen3-30b-a3b-gguf": {
    name: "models.recommended.qwen3_30b.name",
    reason: "models.recommended.qwen3_30b.reason",
  },
};

const STATUS_LABEL: Record<RecommendedModel["status"], OnboardingKey> = {
  fits_vram: "onboarding.status.fitsVram",
  moe_offload: "onboarding.status.moeOffload",
  partial_ram: "onboarding.status.partialRam",
  too_large: "onboarding.status.tooLarge",
};

function engineLabel(spec: EngineSpecView): string {
  if (spec.backend === "cuda") {
    const version = spec.id.match(/-cuda-([\d.]+)/)?.[1];
    return version ? `CUDA ${version}` : "CUDA";
  }
  return spec.backend.toUpperCase();
}

const QUANT_TOKEN = /^(?:BF16|F16|F32|Q\d|IQ\d)/i;

/**
 * Extracts the quantization tag from a recommended group id
 * (e.g. `gemma-3-4b-it-UD-Q4_K_M` → `UD-Q4_K_M`).
 */
function quantTag(quantId: string | null): string | null {
  if (!quantId) return null;
  const base = (quantId.split("/").pop() ?? quantId).replace(/\.gguf$/i, "");
  const parts = base.split(/[-. ]/).filter(Boolean);
  for (let index = parts.length - 1; index >= 0; index -= 1) {
    const part = parts[index];
    if (!part || !QUANT_TOKEN.test(part)) continue;
    const tag = part.toUpperCase();
    return parts[index - 1]?.toUpperCase() === "UD" ? `UD-${tag}` : tag;
  }
  return null;
}

export function Onboarding() {
  const settings = useUi((state) => state.settings);
  const setSettings = useUi((state) => state.setSettings);
  const hardware = useUi((state) => state.hardware);
  const setHardware = useUi((state) => state.setHardware);
  const engineStatus = useUi((state) => state.engineStatus);
  const setEngineStatus = useUi((state) => state.setEngineStatus);
  const engineSpecs = useUi((state) => state.engineSpecs);
  const setEngineSpecs = useUi((state) => state.setEngineSpecs);
  const engineProgress = useUi((state) => state.engineProgress);
  const setEngineProgress = useUi((state) => state.setEngineProgress);
  const models = useUi((state) => state.models);
  const setModels = useUi((state) => state.setModels);
  const setSelectedModel = useUi((state) => state.setSelectedModel);
  const selectedModelId = useUi((state) => state.selectedModelId);
  const modelDownload = useUi((state) => state.modelDownload) as DownloadProgress | null;
  const setModelDownload = useUi((state) => state.setModelDownload);
  const setDownloadRequest = useUi((state) => state.setDownloadRequest);
  const setDownloadPaused = useUi((state) => state.setDownloadPaused);
  const downloadRequest = useUi((state) => state.downloadRequest);

  const [step, setStep] = useState(0);
  const [introDone, setIntroDone] = useState(false);
  const [recommended, setRecommended] = useState<RecommendedModel[]>([]);
  const [installing, setInstalling] = useState(false);
  const [hardwareError, setHardwareError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<{
    repo: string;
    message: string;
  } | null>(null);
  const t = useT();

  useEffect(() => {
    if (!isTauri() || useUi.getState().models.length) return;
    let alive = true;
    ipc.modelsList()
      .then((list) => {
        if (alive && !useUi.getState().models.length) setModels(list);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [setModels]);

  useEffect(() => {
    if (!isTauri()) return;
    let alive = true;
    if (!hardware) {
      ipc
        .hardwareDetect()
        .then((report) => {
          if (alive) setHardware(report);
        })
        .catch((cause) => {
          if (alive) setHardwareError(toAppError(cause).message);
        });
    }
    Promise.all([ipc.engineSpecs(), ipc.engineStatus()])
      .then(([specs, status]) => {
        if (!alive) return;
        setEngineSpecs(specs);
        setEngineStatus(status);
      })
      .catch(() => undefined);
    ipc
      .hfRecommended()
      .then((items) => {
        if (alive) setRecommended(items);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [
    hardware,
    setEngineSpecs,
    setEngineStatus,
    setHardware,
  ]);

  const finish = async () => {
    const next = { ...settings, onboardingCompleted: true };
    setSettings(next);
    await ipc.settingsSet(next).catch(() => undefined);
  };

  const install = async () => {
    const spec =
      engineSpecs.find((item) => item.recommended) ?? engineSpecs[0];
    if (!spec || installing) return;
    setInstalling(true);
    setError(null);
    try {
      await ipc.engineInstall(spec.id, setEngineProgress);
      setEngineStatus(await ipc.engineStatus());
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setInstalling(false);
      setEngineProgress(null);
    }
  };

  const importLocal = async () => {
    if (!isTauri()) return;
    setError(null);
    try {
      const selected = await open({
        multiple: false,
        filters: [{ name: "GGUF", extensions: ["gguf"] }],
      });
      if (typeof selected !== "string") return;
      const imported = await ipc.modelsImport([selected], null);
      const list = await ipc.modelsList();
      setModels(list);
      setSelectedModel(imported[0]?.id ?? list[0]?.id ?? null);
    } catch (cause) {
      setError(toAppError(cause).message);
    }
  };

  const downloadRecommended = async (item: RecommendedModel) => {
    if (modelDownload) return;
    setError(null);
    setDownloadError((current) => (current?.repo === item.repo ? null : current));
    const installed = models.find(
      (model) => model.sourceRepo === item.repo && !isLowQuantModel(model),
    );
    if (installed) {
      setSelectedModel(installed.id);
      return;
    }
    if (!item.quantId) {
      setDownloadError({ repo: item.repo, message: t("onboarding.noQuant") });
      return;
    }

    setDownloadPaused(false);
    try {
      const files = await ipc.hfRepoFiles(item.repo);
      const group = quantGroups(files).find((candidate) => candidate.key === item.quantId);
      if (!group || !group.files.every((file, index) =>
        (file.splitCount ?? 1) === group.files.length && (file.splitIndex ?? 1) === index + 1
      )) {
        throw new Error(t("onboarding.incompleteQuant"));
      }

      const request = {
        repo: item.repo,
        files: group.files.map((file) => file.filename),
        mmproj: item.mmprojId,
        modelName: item.name,
      };
      setDownloadRequest(request);
      const model = await ipc.downloadModel(request, setModelDownload);
      setModelDownload(null);
      setDownloadRequest(null);
      setModels(await ipc.modelsList());
      setSelectedModel(model.id);
    } catch (cause) {
      const failure = toAppError(cause);
      if (failure.code === "download_paused") {
        setDownloadPaused(true);
      } else {
        setDownloadPaused(false);
        setModelDownload(null);
        setDownloadRequest(null);
        if (failure.code !== "download_cancelled") {
          setDownloadError({ repo: item.repo, message: failure.message });
        }
      }
    }
  };

  const cancelDownload = async () => {
    if (modelDownload) {
      await ipc.downloadCancel(modelDownload.downloadId).catch(() => undefined);
    }
    setModelDownload(null);
    setDownloadRequest(null);
    setDownloadPaused(false);
  };

  const gpu = hardware?.gpus[0] ?? null;
  const backend = gpu?.backends[0]
    ? gpu.backends[0].toUpperCase()
    : hardware
      ? "CPU"
      : "—";
  const engineReady =
    engineStatus.state === "installed" || engineStatus.state === "ready";
  const spec = engineSpecs.find((item) => item.recommended) ?? engineSpecs[0];

  const finishIntro = useCallback(() => setIntroDone(true), []);

  if (!introDone) {
    return <TokuIntro onDone={finishIntro} />;
  }

  return (
    <div className="fixed inset-0 z-50 flex flex-col bg-canvas">
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-line px-5">
        <div className="flex items-center gap-2 text-[12px] text-ink">
          <img
            src="/favicon.png"
            alt=""
            width={14}
            height={14}
            draggable={false}
            className="rounded-[2px]"
          />
          Toku
        </div>
        <button
          type="button"
          onClick={finish}
          className="text-[11.5px] text-ink-3 transition-colors hover:text-ink-2"
        >
          {t("onboarding.skip")}
        </button>
      </div>

      <div className="flex min-h-0 flex-1 items-center justify-center px-6">
        <div className="w-full max-w-[560px]">
          <div className="flex h-[108px] items-center justify-center">
            <CompanionSlot
              size={108}
              state={
                step === 0 && !hardware
                  ? "thinking"
                  : installing
                    ? "downloading"
                    : "idle"
              }
              progress={
                engineProgress ? engineProgress.percent / 100 : undefined
              }
              track
            />
          </div>

          <AnimatePresence mode="wait">
            {step === 0 ? (
              <motion.div
                key="step-1"
                initial={{ opacity: 0, y: 6 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={{ duration: 0.16 }}
                className="mt-6"
              >
                <h1 className="text-center text-[16px] font-medium tracking-[-0.02em] text-ink">
                  {hardware
                    ? t("onboarding.hardwareReadyTitle")
                    : t("onboarding.detectingTitle")}
                </h1>
                <p className="mt-1.5 text-center text-[12px] text-ink-3">
                  {t("onboarding.localNote")}
                </p>

                <div className="mt-6 rounded-lg border border-line">
                  <Fact
                    label={t("onboarding.cpu")}
                    value={hardware?.cpuName ?? t("onboarding.detecting")}
                    note={
                      hardware
                        ? t("onboarding.coresThreads", {
                            cores: hardware.cpuPhysicalCores,
                            threads: hardware.cpuLogicalCores,
                          })
                        : undefined
                    }
                  />
                  <Fact
                    label={t("onboarding.gpu")}
                    value={
                      gpu?.name ??
                      (hardware ? t("onboarding.noDiscreteGpu") : t("onboarding.detecting"))
                    }
                    note={gpu ? `${formatBytes(gpu.totalBytes ?? 0)} · ${backend}` : backend}
                  />
                  <Fact
                    label={t("onboarding.memory")}
                    value={
                      hardware ? formatBytes(hardware.ramTotalBytes) : t("onboarding.detecting")
                    }
                    note={
                      hardware
                        ? t("onboarding.freeRam", {
                            size: formatBytes(hardware.ramAvailableBytes),
                          })
                        : undefined
                    }
                    last
                  />
                </div>

                {hardwareError ? (
                  <div className="mt-3 text-center text-[11px] text-[#DC2626]">
                    {hardwareError}
                  </div>
                ) : null}

                <button
                  type="button"
                  disabled={!hardware && !hardwareError}
                  onClick={() => setStep(1)}
                  className="mt-6 flex h-9 w-full items-center justify-center gap-1.5 rounded-md bg-accent text-[12.5px] font-medium text-white transition-colors hover:bg-accent-hover disabled:opacity-40"
                >
                  {hardware ? t("common.next") : t("onboarding.detecting")}
                  {hardware ? <ArrowRight size={13} /> : null}
                </button>
              </motion.div>
            ) : step === 1 ? (
              <motion.div
                key="step-2"
                initial={{ opacity: 0, y: 6 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={spring}
                className="mt-6"
              >
                <h1 className="text-center text-[16px] font-medium tracking-[-0.02em] text-ink">
                  {engineReady ? t("onboarding.engineReadyTitle") : t("onboarding.engineInstallTitle")}
                </h1>
                <p className="mt-1.5 text-center text-[12px] text-ink-3">
                  {engineReady
                    ? t("onboarding.engineReadyNote")
                    : t("onboarding.engineInstallNote")}
                </p>

                {!engineReady ? (
                  <div className="mt-5 rounded-lg border border-line p-3">
                    <div className="flex items-center justify-between gap-3">
                      <div className="min-w-0">
                        <div className="text-[12px] text-ink">
                          {spec ? engineLabel(spec) : t("onboarding.build")}
                        </div>
                        <div className="mt-0.5 font-mono text-[10.5px] text-ink-3">
                          {spec ? formatBytes(spec.sizeBytes) : "—"}
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={install}
                        disabled={!spec || installing}
                        className="h-7 shrink-0 rounded border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-50"
                      >
                        {installing ? t("onboarding.installing") : t("onboarding.install")}
                      </button>
                    </div>
                    {engineProgress ? (
                      <div className="mt-2.5">
                        <div className="h-[2px] overflow-hidden bg-surface-3">
                          <div
                            className="h-full origin-left bg-accent transition-transform duration-150 ease-linear"
                            style={{
                              transform: `scaleX(${Math.max(0, Math.min(100, engineProgress.percent)) / 100})`,
                            }}
                          />
                        </div>
                        <div className="mt-1 flex justify-between font-mono text-[10px] text-ink-3">
                          <span>
                            {t("onboarding.bytesOf", {
                              received: formatBytes(engineProgress.received),
                              total: formatBytes(engineProgress.total),
                            })}
                          </span>
                          <span>{engineProgress.percent.toFixed(0)}%</span>
                        </div>
                      </div>
                    ) : null}
                  </div>
                ) : null}

                <div className="mt-4 grid grid-cols-2 gap-1.5">
                  {recommended.slice(0, 2).map((item) => {
                    const installed = models.find(
                      (model) =>
                        model.sourceRepo === item.repo && !isLowQuantModel(model),
                    );
                    const lowInstalled = models.find(
                      (model) =>
                        model.sourceRepo === item.repo && isLowQuantModel(model),
                    );
                    const text = RECOMMENDED_TEXT[item.repo.toLowerCase()];
                    const label = text ? t(text.name) : item.name;
                    const reason = text ? t(text.reason) : item.reason;
                    const progress = modelDownload?.repo === item.repo ? modelDownload : null;
                    const downloading =
                      !installed &&
                      (modelDownload?.repo === item.repo ||
                        (!modelDownload && downloadRequest?.repo === item.repo));
                    const percent = progress ? Math.min(100, Math.max(0, progress.percent)) : 0;
                    const failure = downloadError?.repo === item.repo ? downloadError : null;
                    const active =
                      (installed !== undefined && installed.id === selectedModelId) || downloading;
                    const busy = modelDownload !== null || downloadRequest !== null;
                    const tooLarge = item.status === "too_large";
                    const tag = quantTag(item.quantId);
                    return (
                      <div
                        key={item.repo}
                        data-onboarding-model={item.repo}
                        className={cn(
                          "flex min-w-0 flex-col rounded-md border bg-surface-1 p-2.5 transition-colors",
                          active ? "border-accent-hover" : "border-line",
                        )}
                      >
                        <div className="flex min-w-0 items-center gap-2">
                          <ModelBrandIcon name={item.repo} size={18} />
                          <span className="truncate text-[11.5px] text-ink">{label}</span>
                          {lowInstalled ? (
                            <span
                              title={t("models.lowQuant")}
                              aria-label={t("models.lowQuant")}
                              className="ml-auto inline-grid h-4 w-4 shrink-0 place-items-center rounded border border-[#F59E0B]/40 bg-[#F59E0B]/10 text-[#F59E0B]"
                            >
                              <AlertTriangle size={9} strokeWidth={2.2} />
                            </span>
                          ) : null}
                        </div>
                        <p
                          className="mt-0.5 line-clamp-2 text-[10px] leading-[1.3] text-ink-3"
                          title={reason}
                        >
                          {reason}
                        </p>
                        <div className="mt-1 flex min-w-0 items-center gap-1.5">
                          {tag ? (
                            <span className="shrink-0 rounded bg-surface-3 px-1 py-px font-mono text-[9.5px] text-ink-2">
                              {tag}
                            </span>
                          ) : null}
                          <span className="truncate font-mono text-[10px] tabular-nums text-ink-3">
                            {formatBytes(item.sizeBytes)}
                          </span>
                        </div>
                        <div
                          className={cn(
                            "mt-0.5 truncate text-[10px] leading-[1.3]",
                            tooLarge ? "text-[#DC2626]" : "text-ink-3",
                          )}
                        >
                          {t(STATUS_LABEL[item.status])}
                        </div>

                        <div className="mt-auto pt-2">
                          {installed ? (
                            <span className="inline-flex items-center gap-1 rounded bg-[#DCFCE7] px-1.5 py-0.5 text-[10px] font-medium text-[#15803D]">
                              <Check size={10} strokeWidth={3} />
                              {t("onboarding.downloaded")}
                            </span>
                          ) : downloading ? (
                            <div data-onboarding-progress>
                              <div className="flex items-center justify-between gap-2">
                                <span className="font-mono text-[10px] tabular-nums text-ink-2">
                                  {Math.round(percent)}%
                                </span>
                                <button
                                  type="button"
                                  data-onboarding-cancel
                                  onClick={() => void cancelDownload()}
                                  className="h-6 shrink-0 rounded border border-line px-1.5 text-[10px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                                >
                                  {t("common.cancel")}
                                </button>
                              </div>
                              <div
                                role="progressbar"
                                aria-label={t("onboarding.downloading", { name: item.name })}
                                aria-valuenow={Math.round(percent)}
                                className="mt-1 h-[2px] overflow-hidden bg-surface-3"
                              >
                                <div
                                  className="h-full origin-left bg-accent transition-transform duration-150 ease-linear"
                                  style={{ transform: `scaleX(${percent / 100})` }}
                                />
                              </div>
                            </div>
                          ) : failure ? (
                            <div className="flex items-center justify-between gap-2">
                              <span
                                className="min-w-0 truncate text-[10px] text-[#DC2626]"
                                title={failure.message}
                              >
                                {t("onboarding.downloadFailed")}
                              </span>
                              <button
                                type="button"
                                disabled={busy}
                                onClick={() => void downloadRecommended(item)}
                                className="h-6 shrink-0 rounded border border-line px-1.5 text-[10px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:cursor-default disabled:opacity-50"
                              >
                                {t("common.retry")}
                              </button>
                            </div>
                          ) : (
                            <button
                              type="button"
                              disabled={busy}
                              onClick={() => void downloadRecommended(item)}
                              className="h-6 w-full rounded border border-line px-1.5 text-[10.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:cursor-default disabled:opacity-50"
                            >
                              {t("onboarding.download")}
                            </button>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>

                {modelDownload &&
                !recommended
                  .slice(0, 2)
                  .some((item) => item.repo === modelDownload.repo) ? (
                  <div className="mt-3 flex items-center justify-between gap-3 rounded border border-line bg-surface-1 px-3 py-2">
                    <span className="min-w-0 truncate text-[11px] text-ink-2">
                      {t("onboarding.downloading", {
                        name: downloadRequest?.modelName ?? modelDownload.repo,
                      })}{" "}
                      · {Math.round(modelDownload.percent)}%
                    </span>
                    <button
                      type="button"
                      data-onboarding-cancel
                      onClick={() => void cancelDownload()}
                      className="h-7 shrink-0 rounded border border-line px-2.5 text-[11px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                    >
                      {t("common.cancel")}
                    </button>
                  </div>
                ) : null}

                <div className="mt-4 flex items-center justify-between gap-3">
                  <button
                    type="button"
                    onClick={importLocal}
                    className="flex h-8 items-center gap-1.5 rounded border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                  >
                    <FolderOpen size={12} />
                    {t("onboarding.importGguf")}
                  </button>
                  <button
                    type="button"
                    onClick={finish}
                    className="flex h-8 items-center gap-1.5 rounded-md bg-accent px-3 text-[12px] font-medium text-white transition-colors hover:bg-accent-hover"
                  >
                    {t("onboarding.openToku")}
                    <ArrowRight size={13} />
                  </button>
                </div>
                {error ? (
                  <div className="mt-2 text-[11px] text-[#DC2626]">{error}</div>
                ) : null}
                {models.length > 0 ? (
                  <div className="mt-2 text-[10.5px] text-ink-3">
                    {t("onboarding.libraryCount", { n: models.length })}
                  </div>
                ) : null}
              </motion.div>
            ) : null}
          </AnimatePresence>

          <div className="mt-6 flex justify-center gap-1.5">
            {[0, 1].map((index) => (
              <span
                key={index}
                className={cn(
                  "h-1 w-1 rounded-full transition-colors",
                  index === step ? "bg-accent" : "bg-surface-3",
                )}
              />
            ))}
          </div>
        </div>
      </div>

      {installing ? (
        <div className="pointer-events-none fixed bottom-4 right-4 flex items-center gap-2 rounded border border-line bg-surface-1 px-2.5 py-1.5 text-[10.5px] text-ink-3">
          <Loader2 size={11} className="animate-spin" />
          {t("onboarding.installingEngine")}
        </div>
      ) : null}
    </div>
  );
}

function Fact({
  label,
  value,
  note,
  last,
}: {
  label: string;
  value: string;
  note?: string;
  last?: boolean;
}) {
  return (
    <div
      className={cn(
        "flex items-start justify-between gap-4 px-3 py-2.5",
        last ? undefined : "border-b border-line",
      )}
    >
      <span className="shrink-0 text-[11px] text-ink-3">{label}</span>
      <div className="min-w-0 text-right">
        <div className="truncate text-[12px] text-ink">{value}</div>
        {note ? (
          <div className="mt-0.5 font-mono text-[10px] text-ink-3">{note}</div>
        ) : null}
      </div>
    </div>
  );
}
