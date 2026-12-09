import { useEffect, useState } from "react";
import { Pause, Play, X } from "lucide-react";
import { ipc, isTauri, toAppError } from "@/ipc/client";
import type { DownloadRequest, FitStatus, RecommendedModel } from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { useUi } from "@/store/ui";
import { formatBytes, repoName, visibleGroups } from "./format";
import { ModelBrandIcon } from "./ModelBrandIcon";

const STATUS_LABEL: Record<FitStatus, string> = {
  fits_vram: "влезает в VRAM",
  moe_offload: "MoE-оффлоад",
  partial_ram: "часть в RAM",
  too_large: "не поместится",
};

export function RecommendedStrip() {
  const [items, setItems] = useState<RecommendedModel[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const download = useUi((state) => state.modelDownload);
  const downloadPaused = useUi((state) => state.downloadPaused);
  const setModels = useUi((state) => state.setModels);
  const setSelectedModel = useUi((state) => state.setSelectedModel);
  const setModelDownload = useUi((state) => state.setModelDownload);
  const setDownloadRequest = useUi((state) => state.setDownloadRequest);
  const setDownloadPaused = useUi((state) => state.setDownloadPaused);

  useEffect(() => {
    if (!isTauri()) return;
    let alive = true;
    ipc
      .hfRecommended()
      .then((next) => {
        if (alive) setItems(next);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  const finish = async (modelId: string) => {
    setModelDownload(null);
    setDownloadRequest(null);
    setDownloadPaused(false);
    const models = await ipc.modelsList();
    setModels(models);
    setSelectedModel(modelId);
  };

  const install = async (item: RecommendedModel) => {
    if (busy) return;
    if (download && !(downloadPaused && download.repo === item.repo)) return;
    setBusy(item.repo);
    setError(null);
    setDownloadPaused(false);
    try {
      const files = await ipc.hfRepoFiles(item.repo);
      const groups = visibleGroups(files);
      const group =
        groups.find((candidate) => candidate.sizeBytes === item.sizeBytes) ??
        groups[0];
      if (!group) throw new Error("В репозитории не найден полный квант.");
      const request: DownloadRequest = {
        repo: item.repo,
        files: group.files.map((file) => file.filename),
        mmproj: item.mmprojId,
        modelName: item.name,
      };
      setDownloadRequest(request);
      const model = await ipc.downloadModel(request, setModelDownload);
      await finish(model.id);
    } catch (cause) {
      const failure = toAppError(cause);
      if (failure.code === "download_paused") {
        setDownloadPaused(true);
      } else {
        setModelDownload(null);
        setDownloadRequest(null);
        if (failure.code !== "download_cancelled") setError(failure.message);
      }
    } finally {
      setBusy(null);
    }
  };

  const pause = async () => {
    if (!download) return;
    await ipc.downloadPause(download.downloadId).catch(() => undefined);
  };

  const cancel = async () => {
    if (!download) return;
    await ipc.downloadCancel(download.downloadId).catch(() => undefined);
    setModelDownload(null);
    setDownloadRequest(null);
    setDownloadPaused(false);
  };

  if (!isTauri() || items.length === 0) return null;

  return (
    <div className="mt-3 shrink-0 px-6">
      <div className="text-[10.5px] uppercase tracking-[0.08em] text-ink-3">
        Подобрано под ваш ПК
      </div>
      <div className="mt-1.5 grid grid-cols-2 gap-1.5">
        {items.slice(0, 4).map((item) => {
          const active = download?.repo === item.repo;
          const percent = active ? Math.round(download.percent) : 0;
          const speed = active ? formatBytes(download.bytesPerSec) : "";
          const tooLarge = item.status === "too_large";
          return (
            <div
              key={item.repo}
              data-recommended-card
              className="flex min-w-0 flex-col rounded-md border border-line bg-surface-1 p-2.5"
            >
              <div className="flex min-w-0 items-center gap-2">
                <ModelBrandIcon name={repoName(item.repo)} size={16} />
                <span className="truncate text-[11.5px] text-ink">
                  {item.name}
                </span>
              </div>
              <p className="mt-1 line-clamp-2 min-h-[2.4em] text-[10.5px] leading-[1.35] text-ink-3">
                {item.reason}
              </p>

              {active ? (
                <div className="mt-auto pt-2" data-recommended-progress>
                  <div className="flex items-center justify-between gap-1.5">
                    <span className="min-w-0 truncate font-mono text-[9.5px] tabular-nums text-ink-2">
                      {downloadPaused
                        ? "Пауза"
                        : `${percent}% · ${speed}/с`}
                    </span>
                    <span className="flex shrink-0 items-center gap-0.5">
                      <button
                        type="button"
                        aria-label={downloadPaused ? "Продолжить" : "Пауза"}
                        onClick={() =>
                          downloadPaused ? install(item) : pause()
                        }
                        className="flex h-5 w-5 items-center justify-center rounded border border-line text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
                      >
                        {downloadPaused ? (
                          <Play size={10} />
                        ) : (
                          <Pause size={10} />
                        )}
                      </button>
                      <button
                        type="button"
                        aria-label="Отменить загрузку"
                        onClick={cancel}
                        className="flex h-5 w-5 items-center justify-center rounded border border-line text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
                      >
                        <X size={10} />
                      </button>
                    </span>
                  </div>
                  <div className="mt-1 h-[3px] overflow-hidden bg-surface-3">
                    <div
                      className="h-full origin-left bg-accent transition-transform duration-150 ease-linear"
                      style={{ transform: `scaleX(${percent / 100})` }}
                    />
                  </div>
                </div>
              ) : (
                <div className="mt-auto flex items-center justify-between gap-2 pt-2">
                  <span className="min-w-0 flex-1">
                    <span className="block font-mono text-[10px] tabular-nums text-ink-3">
                      {formatBytes(item.sizeBytes)}
                    </span>
                    <span
                      className={cn(
                        "block text-[10px] leading-tight",
                        tooLarge ? "text-[#DC2626]" : "text-ink-3",
                      )}
                    >
                      {tooLarge ? "Не поместится" : STATUS_LABEL[item.status]}
                    </span>
                  </span>
                  <button
                    type="button"
                    disabled={busy !== null || download !== null}
                    onClick={() => install(item)}
                    className={cn(
                      "h-6 shrink-0 rounded border px-1.5 text-[10.5px] transition-colors",
                      "border-line text-ink-2 hover:bg-surface-3 hover:text-ink",
                      "disabled:cursor-default disabled:opacity-50",
                    )}
                  >
                    Скачать
                  </button>
                </div>
              )}
            </div>
          );
        })}
      </div>
      {error ? (
        <div className="mt-1.5 text-[10.5px] text-[#DC2626]">{error}</div>
      ) : null}
    </div>
  );
}
