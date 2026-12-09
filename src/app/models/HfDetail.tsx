import { useEffect, useMemo, useState } from "react";
import { AlertCircle, Pause, X } from "lucide-react";
import { Select } from "@/components/Select";
import { useT, getActiveLocale } from "@/i18n";
import { localizeBackendNote } from "@/i18n/backend";
import type { ModelsKey } from "@/i18n/models";
import { ipc, toAppError } from "@/ipc/client";
import type {
  DownloadProgress,
  FitStatus,
  HfSearchResult,
  LocalModel,
  ModelFile,
  RepoAssessment,
} from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { useUi } from "@/store/ui";
import {
  compactCount,
  formatBytes,
  mmprojFiles,
  repoName,
  visibleGroups,
} from "./format";
import { ModelBrandIcon } from "./ModelBrandIcon";

const PHASE_KEY: Record<DownloadProgress["phase"], ModelsKey> = {
  connecting: "models.phase.connecting",
  downloading: "models.phase.downloading",
  verifying: "models.phase.verifying",
  done: "models.phase.done",
  paused: "models.phase.paused",
  failed: "models.phase.failed",
  cancelled: "models.phase.cancelled",
};

const STATUS_KEY: Record<FitStatus, ModelsKey> = {
  fits_vram: "models.fit.fitsVram",
  moe_offload: "models.fit.moeOffload",
  partial_ram: "models.fit.partialRam",
  too_large: "models.fit.tooLarge",
};

/** A quant token such as Q4_K_M, IQ4_XS or BF16, optionally UD-prefixed. */
const QUANT_TOKEN =
  /^(?:BF16|F16|F32|FP16|FP32|IQ\d[A-Z0-9_]*|Q\d[A-Z0-9_]*)$/i;

/**
 * Derives a compact quantization tag from any GGUF label or filename, so long
 * names such as "Huihui-Qwen4-27B-abliterated-UD-Q4_K_M.gguf" still reveal the
 * quant. Keeps the "UD-" prefix when present.
 */
export function quantTag(label: string): string {
  const stem = (label.split("/").pop() ?? label)
    .replace(/\.gguf$/i, "")
    .replace(/-\d{5}-of-\d{5}$/i, "");
  const tokens = stem.split(/[-.\s]+/).filter(Boolean);
  for (let index = tokens.length - 1; index >= 0; index -= 1) {
    const token = tokens[index];
    if (!token || !QUANT_TOKEN.test(token)) continue;
    const tag = token.toUpperCase();
    return tokens[index - 1]?.toUpperCase() === "UD" ? `UD-${tag}` : tag;
  }
  return tokens.at(-1)?.toUpperCase() ?? label;
}

/**
 * Low-bit quantizations (IQ1/IQ2/IQ3, plain Q2/Q3) are flagged because they
 * tend to degrade instruction following and tool use. Q4 and above are fine.
 * Accepts a bare quant label, a filename or a full model path.
 */
export function isLowQuant(value: string): boolean {
  return value
    .split(/[^a-z0-9]+/i)
    .filter(Boolean)
    .some((token) => {
      const upper = token.toUpperCase();
      return (
        upper === "Q2" ||
        upper === "Q3" ||
        upper.startsWith("IQ1") ||
        upper.startsWith("IQ2") ||
        upper.startsWith("IQ3")
      );
    });
}

/** Checks the model name, quant label and path, which may all carry the bit. */
export function isLowQuantModel(
  model: Pick<LocalModel, "name" | "quantization" | "path">,
): boolean {
  return isLowQuant(
    [model.name, model.quantization ?? "", model.path].join(" "),
  );
}

/** Splits a filename into lowercase tokens used to detect variant markers. */
function variantTokens(value: string): string[] {
  return value
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
}

/**
 * Compact marker that tells apart two groups with the same clean quant tag
 * (UD, imatrix, repack, a short filename suffix). The tag stays primary and
 * the full filename remains available in the row title.
 */
export function quantVariant(filename: string, tag: string): string | null {
  const path = filename.replace(/\\/g, "/");
  const stem = (path.split("/").pop() ?? path)
    .replace(/\.gguf$/i, "")
    .replace(/-\d{5}-of-\d{5}$/i, "");
  const tokens = variantTokens(path);
  const markers: string[] = [];
  if (tokens.includes("ud")) markers.push("UD");
  if (tokens.includes("imatrix")) markers.push("imatrix");
  if (markers.length > 0) return markers.join(" · ");

  const base = tag.replace(/^UD-/, "").toLowerCase();
  const index = stem.toLowerCase().lastIndexOf(base);
  if (index >= 0) {
    const suffix = stem
      .slice(index + base.length)
      .replace(/^[-._\s]+/, "")
      .replace(/[-._\s]+$/, "");
    if (suffix) return suffix.slice(0, 24);
  }
  return null;
}

/** GiB with one decimal in the active locale, matching format.ts helpers. */
function freeRamGiB(bytes: number): string {
  return new Intl.NumberFormat(getActiveLocale(), {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  }).format(bytes / 1024 ** 3);
}

/** The backend now sends these fields; contracts.ts stays untouched. */
type AssessmentWithRam = RepoAssessment & {
  ramAvailableBytes?: number;
  ramFreeShort?: boolean;
};

interface HfDetailProps {
  repo: string;
  summary: HfSearchResult | null;
  onDownloaded: (model: LocalModel) => void;
}

export function HfDetail({ repo, summary, onDownloaded }: HfDetailProps) {
  const t = useT();
  const [files, setFiles] = useState<ModelFile[] | null>(null);
  const [assessment, setAssessment] = useState<RepoAssessment | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [mmproj, setMmproj] = useState("");
  const [progress, setProgress] = useState<DownloadProgress | null>(null);
  const [downloading, setDownloading] = useState(false);
  const [paused, setPaused] = useState(false);
  const setModelDownload = useUi((state) => state.setModelDownload);
  const setDownloadRequest = useUi((state) => state.setDownloadRequest);
  const setDownloadPaused = useUi((state) => state.setDownloadPaused);
  const activeDownload = useUi((state) => state.modelDownload);

  const track = (next: DownloadProgress | null) => {
    setProgress(next);
    setModelDownload(next);
  };

  useEffect(() => {
    let alive = true;
    setLoading(true);
    setError(null);
    setFiles(null);
    setAssessment(null);
    setActiveKey(null);
    setMmproj("");
    Promise.all([
      ipc.hfRepoFiles(repo),
      ipc.hfAssess(repo).catch(() => null),
    ])
      .then(([nextFiles, nextAssessment]) => {
        if (!alive) return;
        const groups = visibleGroups(nextFiles);
        const recommended = nextAssessment?.quants.find(
          (quant) => quant.recommended,
        );
        const recommendedGroup = recommended
          ? groups.find((group) => group.sizeBytes === recommended.sizeBytes)
          : null;
        setFiles(nextFiles);
        setAssessment(nextAssessment);
        setActiveKey(recommendedGroup?.key ?? groups[0]?.key ?? null);
        setMmproj(
          nextAssessment?.mmprojs.find((item) => item.recommended)?.id ?? "",
        );
      })
      .catch((cause) => {
        if (alive) setError(toAppError(cause).message);
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [repo]);

  const groups = useMemo(
    () => (files ? visibleGroups(files) : []),
    [files],
  );
  const active = groups.find((group) => group.key === activeKey) ?? null;
  const estimate =
    active && assessment
      ? (assessment.quants.find(
          (quant) => quant.sizeBytes === active.sizeBytes,
        ) ?? null)
      : null;
  const ram = assessment as AssessmentWithRam | null;

  const rows = useMemo(() => {
    const entries = groups.map((group) => {
      const quant =
        assessment?.quants.find(
          (item) => item.sizeBytes === group.sizeBytes,
        ) ?? null;
      const filename = group.files[0]?.filename ?? group.quantization;
      const tag = quantTag(quant?.label ?? group.quantization);
      return {
        group,
        quant,
        filename,
        tag,
        baseTag: tag.replace(/^UD-/, ""),
      };
    });
    const counts = new Map<string, number>();
    for (const entry of entries) {
      counts.set(entry.baseTag, (counts.get(entry.baseTag) ?? 0) + 1);
    }
    return entries.map((entry) => {
      const duplicate = (counts.get(entry.baseTag) ?? 0) > 1;
      return {
        ...entry,
        duplicate,
        tag: duplicate ? entry.baseTag : entry.tag,
        variant: duplicate
          ? quantVariant(entry.filename, entry.tag)
          : null,
      };
    });
  }, [groups, assessment]);

  const projectors = useMemo(() => {
    if (assessment && assessment.mmprojs.length > 0) {
      return assessment.mmprojs.map((item) => ({
        id: item.id,
        label: `${item.label} · ${formatBytes(item.sizeBytes)}${
          item.recommended ? ` · ${t("models.recommendedLower")}` : ""
        }`,
      }));
    }
    return (files ? mmprojFiles(files) : []).map((file) => ({
      id: file.filename,
      label: `${file.filename.split("/").pop() ?? file.filename} · ${formatBytes(file.sizeBytes)}`,
    }));
  }, [assessment, files, t]);

  const start = async () => {
    if (!active || downloading) return;
    if (activeDownload && !(paused && activeDownload.repo === repo)) return;
    setDownloading(true);
    setError(null);
    track(null);
    setPaused(false);
    setDownloadPaused(false);
    try {
      const request = {
        repo,
        files: active.files.map((file) => file.filename),
        mmproj: mmproj || null,
        modelName: repoName(repo),
      };
      setDownloadRequest(request);
      const model = await ipc.downloadModel(request, track);
      track(null);
      setDownloadRequest(null);
      onDownloaded(model);
    } catch (cause) {
      const failure = toAppError(cause);
      if (failure.code === "download_paused") {
        setPaused(true);
        setDownloadPaused(true);
      } else if (failure.code === "download_cancelled") {
        setPaused(false);
        track(null);
        setDownloadRequest(null);
      } else {
        setError(
          failure.code === "hf_auth_required"
            ? `${failure.message} ${t("models.errTokenSettings")}`
            : failure.message,
        );
        track(null);
        setDownloadRequest(null);
      }
    } finally {
      setDownloading(false);
    }
  };

  const pause = async () => {
    if (progress) {
      setDownloadPaused(true);
      await ipc.downloadPause(progress.downloadId);
    }
  };

  const cancel = async () => {
    if (progress) await ipc.downloadCancel(progress.downloadId).catch(() => false);
    track(null);
    setPaused(false);
    setDownloadPaused(false);
    setDownloadRequest(null);
  };

  return (
    <div className="flex h-full flex-col" data-hf-detail>
      <div className="border-b border-line px-4 py-3">
        <div className="flex min-w-0 items-center gap-2">
          <ModelBrandIcon name={repoName(repo)} size={16} />
          <div className="truncate text-[12.5px] text-ink" title={repo}>
            {repo}
          </div>
        </div>
        <div className="mt-1.5 flex items-center gap-2.5 text-[10.5px] text-ink-3">
          {summary ? (
            <>
              <span className="font-mono">
                {t("models.downloads", { n: compactCount(summary.downloads) })}
              </span>
              <span>·</span>
              <span className="font-mono">{summary.likes} ♥</span>
              {summary.gated ? (
                <>
                  <span>·</span>
                  <span className="text-[#D97706]">gated</span>
                </>
              ) : null}
            </>
          ) : null}
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        {loading ? (
          <div className="py-2 text-[11.5px] text-ink-3">
            {t("models.loadingFiles")}
          </div>
        ) : error ? (
          <div className="flex items-start gap-2 text-[11.5px] leading-relaxed text-[#DC2626]">
            <AlertCircle size={14} className="mt-0.5 shrink-0" />
            <span>{error}</span>
          </div>
        ) : groups.length === 0 ? (
          <div className="py-2 text-[11.5px] text-ink-3">
            {t("models.noGguf")}
          </div>
        ) : (
          <>
            <div className="text-[10.5px] uppercase tracking-[0.08em] text-ink-3">
              {t("models.quants")}
            </div>
            <div className="mt-1.5 space-y-0.5">
              {rows.map(
                ({ group, quant, filename, tag, duplicate, variant }) => {
                  const selected = group.key === activeKey;
                  return (
                    <button
                      key={group.key}
                      type="button"
                      aria-pressed={selected}
                      data-quant-row
                      data-recommended={quant?.recommended ? "true" : "false"}
                      onClick={() => setActiveKey(group.key)}
                      className={cn(
                        "flex min-h-8 w-full items-center gap-2 rounded px-2 py-1 text-left transition-colors",
                        selected ? "bg-surface-3" : "hover:bg-surface-2",
                      )}
                    >
                      <span
                        className={cn(
                          "h-1 w-1 shrink-0 rounded-full",
                          selected ? "bg-accent" : "bg-transparent",
                        )}
                      />
                      <span className="min-w-0 flex-1" title={filename}>
                        <span className="flex min-w-0 items-center gap-1.5 whitespace-nowrap font-mono text-[11.5px] leading-tight text-ink">
                          <span data-quant-tag>{tag}</span>
                          {duplicate ? (
                            <span
                              data-quant-variant
                              className="rounded border border-line px-1 font-sans text-[9px] font-normal leading-[14px] text-ink-3"
                            >
                              {variant ?? t("models.variantPlain")}
                            </span>
                          ) : null}
                        </span>
                        <span className="block truncate text-[10px] leading-tight text-ink-3">
                          {filename}
                        </span>
                      </span>
                      {quant?.status === "too_large" ? (
                        <span className="shrink-0 text-[9.5px] text-[#DC2626]">
                          {t("models.wontFit")}
                        </span>
                      ) : quant?.recommended ? (
                        <span className="shrink-0 text-[10px] text-accent">
                          {t("models.recommendedLower")}
                        </span>
                      ) : null}
                      <span className="shrink-0 font-mono text-[10.5px] text-ink-3">
                        {formatBytes(group.sizeBytes)}
                      </span>
                    </button>
                  );
                },
              )}
            </div>

            {projectors.length > 0 ? (
              <div className="mt-3 flex items-center justify-between gap-3">
                <span className="text-[11px] text-ink-3">
                  {t("models.projector")}
                </span>
                <Select
                  label={t("models.projector")}
                  value={mmproj}
                  onChange={setMmproj}
                  options={[
                    { value: "", label: t("models.noProjector") },
                    ...projectors.map((item) => ({
                      value: item.id,
                      label: item.label,
                    })),
                  ]}
                  className="w-[210px]"
                />
              </div>
            ) : null}

            {estimate ? (
              <div className="mt-3 border-t border-line pt-2.5">
                <div className="flex items-center justify-between gap-3 font-mono text-[10.5px] text-ink-3">
                  <span>
                    VRAM {formatBytes(estimate.requiredVramBytes)} · RAM{" "}
                    {formatBytes(estimate.requiredRamBytes)}
                  </span>
                  <span
                    className={cn(
                      estimate.status === "too_large"
                        ? "text-[#DC2626]"
                        : estimate.status === "fits_vram"
                          ? "text-[#34D399]"
                          : "text-[#FBBF24]",
                    )}
                  >
                    {t(STATUS_KEY[estimate.status])}
                  </span>
                </div>
                {ram?.ramFreeShort ? (
                  <div
                    data-free-ram-hint
                    className="mt-1 text-[10px] leading-snug text-[#FBBF24]"
                  >
                    {t("models.freeRamHint", {
                      free: freeRamGiB(ram.ramAvailableBytes ?? 0),
                    })}
                  </div>
                ) : null}
                {estimate.qualityReduced ? (
                  <div className="mt-1 text-[10px] leading-snug text-[#FBBF24]">
                    {t("models.reducedQuality")}
                  </div>
                ) : null}
                {assessment?.note ? (
                  <div className="mt-1 text-[10px] leading-snug text-ink-3">
                    {localizeBackendNote(assessment.note)}
                  </div>
                ) : null}
              </div>
            ) : null}

            {progress ? (
              <div className="mt-3 border-t border-line pt-2.5">
                <div className="flex items-baseline justify-between gap-3">
                  <span className="truncate text-[11px] text-ink-2">
                    {t(PHASE_KEY[progress.phase])} ·{" "}
                    {progress.filename.split("/").pop()}
                  </span>
                  <span className="font-mono text-[10.5px] text-ink-3">
                    {progress.percent.toFixed(0)}%
                  </span>
                </div>
                <div className="mt-1.5 h-[2px] overflow-hidden bg-surface-3">
                  <div
                    className="h-full origin-left bg-accent transition-transform duration-150 ease-linear"
                    style={{
                      transform: `scaleX(${Math.max(0, Math.min(100, progress.percent)) / 100})`,
                    }}
                  />
                </div>
                <div className="mt-1.5 flex items-center justify-between gap-2">
                  <span className="font-mono text-[10px] text-ink-3">
                    {t("models.transfer", {
                      received: formatBytes(progress.received),
                      total: formatBytes(progress.total),
                    })}
                  </span>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      onClick={pause}
                      className="flex h-6 items-center gap-1 rounded border border-line px-1.5 text-[10.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                    >
                      <Pause size={10} />
                      {t("models.pause")}
                    </button>
                    <button
                      type="button"
                      onClick={cancel}
                      className="flex h-6 items-center gap-1 rounded border border-line px-1.5 text-[10.5px] text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
                    >
                      <X size={10} />
                      {t("common.cancel")}
                    </button>
                  </div>
                </div>
              </div>
            ) : null}
          </>
        )}
      </div>

      <div className="border-t border-line px-4 py-3">
        <button
          type="button"
          disabled={!active || downloading}
          onClick={start}
          className={cn(
            "h-8 w-full rounded-md text-[12px] font-medium transition-colors disabled:cursor-default disabled:opacity-40",
            estimate?.status === "too_large"
              ? "border border-line bg-surface-2 text-ink-2 hover:bg-surface-3 hover:text-ink"
              : "bg-accent text-white hover:bg-accent-hover",
          )}
        >
          {downloading
            ? t("models.downloading")
            : active
              ? `${paused ? t("models.resume") : t("models.download")} ${quantTag(estimate?.label ?? active.quantization)} · ${formatBytes(active.sizeBytes)}`
              : t("models.selectQuant")}
        </button>
        <div className="mt-2 text-center text-[10px] text-ink-3">
          {paused ? t("models.pausedHint") : t("models.saveHint")}
        </div>
      </div>
    </div>
  );
}
