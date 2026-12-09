import { Download, Pause, Play, X } from "lucide-react";
import { CompanionSlot } from "@/components/CompanionSlot";
import { ipc, toAppError } from "@/ipc/client";
import { useT } from "@/i18n";
import { useUi } from "@/store/ui";
import { formatBytes, repoName } from "@/app/models/format";

export function ActiveDownloads() {
  const t = useT();
  const download = useUi((state) => state.modelDownload);
  const paused = useUi((state) => state.downloadPaused);
  const request = useUi((state) => state.downloadRequest);
  const setModelDownload = useUi((state) => state.setModelDownload);
  const setDownloadRequest = useUi((state) => state.setDownloadRequest);
  const setDownloadPaused = useUi((state) => state.setDownloadPaused);
  const setModels = useUi((state) => state.setModels);
  const setSelectedModel = useUi((state) => state.setSelectedModel);

  if (!download) return null;

  const percent = Math.max(0, Math.min(100, download.percent));

  const pause = async () => {
    setDownloadPaused(true);
    await ipc.downloadPause(download.downloadId).catch(() => undefined);
  };

  const resume = async () => {
    if (!request) return;
    setDownloadPaused(false);
    try {
      const model = await ipc.downloadModel(request, setModelDownload);
      setModelDownload(null);
      setDownloadRequest(null);
      setDownloadPaused(false);
      const models = await ipc.modelsList();
      setModels(models);
      setSelectedModel(model.id);
    } catch (cause) {
      const failure = toAppError(cause);
      if (failure.code === "download_paused") setDownloadPaused(true);
      else {
        setModelDownload(null);
        setDownloadRequest(null);
      }
    }
  };

  const cancel = async () => {
    await ipc.downloadCancel(download.downloadId).catch(() => undefined);
    setModelDownload(null);
    setDownloadRequest(null);
    setDownloadPaused(false);
  };

  return (
    <div
      data-active-download
      className="flex h-9 shrink-0 items-center gap-2.5 border-t border-line bg-surface-1 px-3"
    >
      <CompanionSlot
        size={22}
        state={paused ? "sleeping" : "downloading"}
        progress={percent / 100}
      />
      <Download size={12} className="shrink-0 text-ink-3" />
      <span className="min-w-0 shrink truncate text-[11.5px] text-ink">
        {repoName(download.repo)}
      </span>
      <span className="hidden min-w-0 shrink truncate font-mono text-[10px] text-ink-3 sm:block">
        {download.filename}
      </span>
      <div className="ml-auto flex shrink-0 items-center gap-2">
        <span className="font-mono text-[10px] tabular-nums text-ink-2">
          {paused ? t("downloads.paused") : `${percent.toFixed(0)}%`}
        </span>
        <span className="hidden font-mono text-[10px] tabular-nums text-ink-3 md:block">
          {paused
            ? ""
            : `${formatBytes(download.bytesPerSec)}${t("common.perSecond")}`}
        </span>
        <div className="h-[3px] w-24 overflow-hidden bg-surface-3">
          <div
            className="h-full origin-left bg-accent transition-transform duration-150 ease-linear"
            style={{ transform: `scaleX(${percent / 100})` }}
          />
        </div>
        <button
          type="button"
          aria-label={paused ? t("downloads.resume") : t("downloads.pause")}
          onClick={paused ? resume : pause}
          disabled={paused && !request}
          className="flex h-5 w-5 items-center justify-center rounded border border-line text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-40"
        >
          {paused ? <Play size={10} /> : <Pause size={10} />}
        </button>
        <button
          type="button"
          aria-label={t("downloads.cancel")}
          onClick={cancel}
          className="flex h-5 w-5 items-center justify-center rounded border border-line text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
        >
          <X size={10} />
        </button>
      </div>
    </div>
  );
}
