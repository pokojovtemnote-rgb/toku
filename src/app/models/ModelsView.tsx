import { useCallback, useEffect, useMemo, useState } from "react";
import { motion } from "framer-motion";
import { open } from "@tauri-apps/plugin-dialog";
import { AlertCircle, AlertTriangle, FilePlus2, FolderOpen, Lock, Search } from "lucide-react";
import { CompanionSlot } from "@/components/CompanionSlot";
import { useT } from "@/i18n";
import type { ModelsKey } from "@/i18n/models";
import { ipc, isTauri, toAppError } from "@/ipc/client";
import type {
  HardwareReport,
  HfSearchResult,
  LocalModel,
} from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";
import { useUi } from "@/store/ui";
import { HfDetail, isLowQuantModel } from "./HfDetail";
import { ModelDetail } from "./ModelDetail";
import { ScanModels } from "./ScanModels";
import { ModelBrandIcon } from "./ModelBrandIcon";
import { RecommendedStrip } from "./RecommendedStrip";
import {
  compactCount,
  displayName,
  formatBytes,
  isMoe,
  isVision,
} from "./format";

type FilterId = "all" | "moe" | "dense" | "vision" | "installed";

const FILTERS: Array<{ id: FilterId; key: ModelsKey }> = [
  { id: "all", key: "models.filter.all" },
  { id: "moe", key: "models.filter.moe" },
  { id: "dense", key: "models.filter.dense" },
  { id: "vision", key: "models.filter.vision" },
  { id: "installed", key: "models.filter.installed" },
];

const PRESETS = [
  { label: "Qwen 4 35B-A3B", query: "Qwen4-35B-A3B" },
  { label: "Qwen3-8B", query: "Qwen3-8B" },
  { label: "Llama", query: "Llama GGUF" },
  { label: "Gemma", query: "Gemma GGUF" },
  { label: "DeepSeek", query: "DeepSeek GGUF" },
];

type Selection =
  | { kind: "installed"; id: string }
  | { kind: "hf"; repo: string }
  | null;

function vramGb(hardware: HardwareReport | null): number | null {
  const gpu = hardware?.gpus[0];
  if (!gpu) return null;
  const bytes =
    gpu.totalBytes ?? (gpu.memoryKind === "unified" ? hardware.ramTotalBytes : null);
  return bytes ? Math.round(bytes / 1024 ** 3) : null;
}

function InstalledRow({
  model,
  selected,
  running,
  onSelect,
}: {
  model: LocalModel;
  selected: boolean;
  running: boolean;
  onSelect: () => void;
}) {
  const t = useT();
  return (
    <button
      type="button"
      onClick={onSelect}
      className={cn(
        "flex h-[52px] w-full items-center gap-3 border-b border-line px-6 text-left transition-colors hover:bg-surface-2",
        selected && "bg-surface-2",
      )}
    >
      <span
        aria-hidden
        className={cn(
          "h-1.5 w-1.5 shrink-0 rounded-full",
          running ? "bg-accent" : selected ? "bg-ink-3" : "bg-transparent",
        )}
      />
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-2">
          <ModelBrandIcon name={model.name} />
          <span className="truncate text-[13px] text-ink">{displayName(model.name)}</span>
          {isLowQuantModel(model) ? (
            <span
              title={t("models.lowQuant")}
              aria-label={t("models.lowQuant")}
              className="inline-grid h-4 w-4 shrink-0 place-items-center rounded border border-[#F59E0B]/40 bg-[#F59E0B]/10 text-[#F59E0B]"
            >
              <AlertTriangle size={9} strokeWidth={2.2} />
            </span>
          ) : null}
          {model.status === "unavailable" ? <span className="text-[10px] text-ink-3">{t("models.unavailable")}</span> : null}
          {model.source.startsWith("external:") ? <span className="text-[10px] text-ink-3">{t(model.source === "external:lmstudio" ? "models.source.lmstudio" : model.source === "external:ollama" ? "models.source.ollama" : "models.source.folder")}</span> : null}
          {running ? (
            <span className="shrink-0 text-[10px] text-accent">
              {t("models.running")}
            </span>
          ) : null}
          {model.mmprojPath ? (
            <span className="shrink-0 rounded border border-line px-1 text-[9.5px] text-ink-3">
              {t("models.badgeVision")}
            </span>
          ) : null}
        </span>
        <span className="mt-0.5 flex items-center gap-1.5 truncate font-mono text-[10.5px] text-ink-3">
          <span>{model.architecture}</span>
          <span>·</span>
          <span>{model.quantization ?? "GGUF"}</span>
          <span>·</span>
          <span>{formatBytes(model.sizeBytes)}</span>
          <span>·</span>
          <span>
            {model.metadata.kind === "moe"
              ? t("models.kind.moe")
              : t("models.kind.dense")}
          </span>
        </span>
      </span>
      <span className="shrink-0 text-[10.5px] text-ink-3">
        {model.source === "local"
          ? t("models.sourceLocal")
          : t("models.sourceDownloaded")}
      </span>
    </button>
  );
}

function HfRow({
  result,
  summary,
  selected,
  onSelect,
}: {
  result: HfSearchResult;
  summary: HfSearchResult | null;
  selected: boolean;
  onSelect: () => void;
}) {
  const model = summary ?? result;
  const t = useT();
  return (
    <button
      type="button"
      onClick={onSelect}
      className={cn(
        "flex h-[52px] w-full items-center gap-3 border-b border-line px-6 text-left transition-colors hover:bg-surface-2",
        selected && "bg-surface-2",
      )}
    >
      <span
        aria-hidden
        className={cn(
          "h-1.5 w-1.5 shrink-0 rounded-full",
          selected ? "bg-ink-3" : "bg-transparent",
        )}
      />
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-1.5">
          <ModelBrandIcon name={model.id} size={18} />
          <span className="truncate text-[13px] text-ink">{model.id}</span>
          {model.gated ? (
            <Lock size={10} strokeWidth={2} className="shrink-0 text-ink-3" />
          ) : null}
        </span>
        <span className="mt-0.5 flex items-center gap-1.5 truncate text-[10.5px] text-ink-3">
          <span>{model.author}</span>
          <span>·</span>
          <span className="font-mono">
            {t("models.downloads", { n: compactCount(model.downloads) })}
          </span>
          <span>·</span>
          <span className="font-mono">{compactCount(model.likes)}</span>
          {isMoe(model) ? (
            <span className="rounded border border-line px-1 text-[9.5px]">
              {t("models.kind.moe")}
            </span>
          ) : null}
          {isVision(model) ? (
            <span className="rounded border border-line px-1 text-[9.5px]">
              {t("models.badgeVision")}
            </span>
          ) : null}
        </span>
      </span>
      <span className="shrink-0 text-[10.5px] text-ink-3">Hugging Face</span>
    </button>
  );
}

export function ModelsView() {
  const t = useT();
  const models = useUi((s) => s.models);
  const setModels = useUi((s) => s.setModels);
  const selectedModelId = useUi((s) => s.selectedModelId);
  const setSelectedModel = useUi((s) => s.setSelectedModel);
  const engine = useUi((s) => s.engineStatus);
  const hardware = useUi((s) => s.hardware);
  const modelDownload = useUi((s) => s.modelDownload);

  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<FilterId>("all");
  const [results, setResults] = useState<HfSearchResult[]>([]);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selection, setSelection] = useState<Selection>(null);
  const [importing, setImporting] = useState(false);

  const refresh = useCallback(async () => {
    const list = await ipc.modelsList();
    setModels(list);
    return list;
  }, [setModels]);

  useEffect(() => {
    if (!isTauri()) return;
    refresh().catch((cause) => setError(toAppError(cause).message));
  }, [refresh]);

  useEffect(() => {
    if (filter === "installed") return;
    const needle = query.trim();
    if (needle.length < 2) {
      setResults([]);
      setSearching(false);
      return;
    }
    let cancelled = false;
    setSearching(true);
    const timer = window.setTimeout(() => {
      ipc
        .hfSearch(needle, 30)
        .then((next) => {
          if (!cancelled) setResults(next);
        })
        .catch((cause) => {
          if (!cancelled) setError(toAppError(cause).message);
        })
        .finally(() => {
          if (!cancelled) setSearching(false);
        });
    }, 350);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [filter, query]);

  const installed = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return models.filter((model) => {
      if (filter === "moe" && model.metadata.kind !== "moe") return false;
      if (filter === "dense" && model.metadata.kind !== "dense") return false;
      if (filter === "vision" && !model.mmprojPath) return false;
      if (!needle) return true;
      return `${model.name} ${model.architecture} ${model.quantization ?? ""}`
        .toLowerCase()
        .includes(needle);
    });
  }, [models, filter, query]);

  const remote = useMemo(() => {
    if (filter === "installed") return [];
    return results.filter((result) => {
      if (filter === "moe" && !isMoe(result)) return false;
      if (filter === "dense" && isMoe(result)) return false;
      if (filter === "vision" && !isVision(result)) return false;
      return true;
    });
  }, [results, filter]);

  const selectedInstalled =
    selection?.kind === "installed"
      ? (models.find((model) => model.id === selection.id) ?? null)
      : null;
  const selectedRepo = selection?.kind === "hf" ? selection.repo : null;
  const selectedSummary = selectedRepo
    ? (results.find((result) => result.id === selectedRepo) ?? null)
    : null;

  // The detail pane follows the visible list. When a search or filter hides
  // the selected row, drop the stale selection so the right side is empty
  // instead of showing a model that is no longer in the results.
  useEffect(() => {
    if (!selection) return;
    const visible =
      selection.kind === "installed"
        ? installed.some((model) => model.id === selection.id)
        : remote.some((result) => result.id === selection.repo);
    if (!visible) setSelection(null);
  }, [installed, remote, selection]);

  const importPaths = useCallback(
    async (paths: string[]) => {
      setImporting(true);
      setError(null);
      try {
        const imported = await ipc.modelsImport(paths, null);
        const list = await refresh();
        const first = imported[0];
        if (first) {
          setSelection({ kind: "installed", id: first.id });
          setSelectedModel(first.id);
        }
        if (imported.length === 0) {
          setError(
            list.length > 0
              ? t("models.errAlreadyAttached")
              : t("models.errNoGguf"),
          );
        }
      } catch (cause) {
        setError(toAppError(cause).message);
      } finally {
        setImporting(false);
      }
    },
    [refresh, setSelectedModel, t],
  );

  const pick = async (directory: boolean) => {
    if (!isTauri()) {
      setError(t("models.errDesktopOnly"));
      return;
    }
    try {
      const picked = await open(
        directory
          ? { directory: true, multiple: false }
          : {
              multiple: true,
              filters: [{ name: "GGUF", extensions: ["gguf"] }],
            },
      );
      if (!picked) return;
      const paths = Array.isArray(picked) ? picked : [picked];
      await importPaths(paths);
    } catch (cause) {
      setError(toAppError(cause).message);
    }
  };

  const vram = vramGb(hardware);

  return (
    <div className="flex h-full min-h-0" data-models-view>
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="shrink-0 px-6 pt-5">
          <div className="flex items-baseline justify-between gap-4">
            <div className="min-w-0">
              <div className="flex items-center gap-2.5">
                <h1 className="text-[15px] font-medium tracking-[-0.01em] text-ink">
                  {t("models.title")}
                </h1>
                <CompanionSlot
                  size={24}
                  track
                  state={modelDownload ? "downloading" : undefined}
                  progress={modelDownload ? modelDownload.percent / 100 : undefined}
                />
              </div>
              <p className="mt-1 truncate text-[11.5px] text-ink-3">
                {vram
                  ? `${t("models.catalog")} · ${vram} ${t("common.gb")} VRAM`
                  : t("models.catalog")}
              </p>
            </div>
            <span className="shrink-0 font-mono text-[10.5px] text-ink-3">
              {filter === "installed" || query.trim().length < 2
                ? t("models.countLocal", { n: installed.length })
                : t("models.countCatalog", { n: remote.length })}
            </span>
          </div>

          <div className="mt-4 flex flex-wrap items-center gap-2">
            <label className="relative h-8 min-w-[200px] flex-1">
              <Search
                size={13}
                strokeWidth={1.7}
                className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-ink-3"
              />
              <input
                type="search"
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder={t("models.searchPlaceholder")}
                aria-label={t("models.searchAria")}
                className="h-8 w-full rounded-md border border-line bg-surface-1 pl-7 pr-2.5 text-[12px] text-ink placeholder:text-ink-3 transition-colors focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
              />
            </label>

            <div className="flex items-center gap-0.5 rounded-md border border-line bg-surface-1 p-0.5">
              {FILTERS.map((item) => {
                const active = filter === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => setFilter(item.id)}
                    aria-pressed={active}
                    className={cn(
                      "relative h-6 rounded px-2 text-[11.5px] transition-colors",
                      active ? "text-ink" : "text-ink-3 hover:text-ink-2",
                    )}
                  >
                    {active ? (
                      <motion.span
                        layoutId="models-filter"
                        transition={spring}
                        className="absolute inset-0 rounded bg-surface-3"
                      />
                    ) : null}
                    <span className="relative">{t(item.key)}</span>
                  </button>
                );
              })}
            </div>

            <div className="ml-auto flex items-center gap-1">
              <button
                type="button"
                onClick={() => pick(false)}
                disabled={importing}
                className="flex h-8 items-center gap-1.5 rounded border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-50"
                title={t("models.attachTitle")}
              >
                <FilePlus2 size={12} strokeWidth={1.8} />
                {t("models.importFile")}
              </button>
              <button
                type="button"
                onClick={() => pick(true)}
                disabled={importing}
                className="flex h-8 items-center gap-1.5 rounded border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-50"
                title={t("models.scanTitle")}
              >
                <FolderOpen size={12} strokeWidth={1.8} />
                {t("models.importFolder")}
              </button>
            </div>
          </div>

          {error ? (
            <div className="mt-2.5 flex items-start gap-1.5 text-[11.5px] text-[#DC2626]">
              <AlertCircle size={12} strokeWidth={1.8} className="mt-0.5 shrink-0" />
              <span className="min-w-0">{error}</span>
              <button
                type="button"
                onClick={() => setError(null)}
                className="ml-auto shrink-0 text-[10.5px] text-ink-3 hover:text-ink"
              >
                {t("common.dismiss")}
              </button>
            </div>
          ) : null}
        </div>

        {query.trim() ? null : <RecommendedStrip />}

        <div className="mt-3 min-h-0 flex-1 overflow-y-auto">
          {filter !== "installed" && query.trim().length < 2 ? (
            <div className="px-6 py-8">
              <div className="text-[11.5px] text-ink-3">
                {t("models.emptyPrompt")}
              </div>
              <div className="mt-3 flex flex-wrap gap-1.5">
                {PRESETS.map((preset) => (
                  <button
                    key={preset.query}
                    type="button"
                    onClick={() => {
                  setFilter("all");
                  setQuery(preset.query);
                }}
                    className="h-6 rounded border border-line px-2 text-[11px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
              {models.length > 0 ? (
                <button
                  type="button"
                  onClick={() => setFilter("installed")}
                  className="mt-4 text-[11.5px] text-ink-2 underline decoration-line-strong underline-offset-4 hover:text-ink"
                >
                  {t("models.showLocal", { n: models.length })}
                </button>
              ) : null}
              <div className="mt-5 max-w-[430px] space-y-1 border-t border-line pt-3 text-[11px] leading-relaxed text-ink-3">
                <p>{t("models.hintImport")}</p>
                <p>{t("models.hintToken")}</p>
              </div>
            </div>
          ) : null}

          <ScanModels />
          {installed.length > 0 ? (
            <>
              <div className="sticky top-0 z-10 flex h-7 items-center justify-between border-b border-line bg-canvas px-6 text-[10.5px] text-ink-3">
                <span>{t("models.localSection")}</span>
                <span className="font-mono">{installed.length}</span>
              </div>
              {installed.map((model) => (
                <InstalledRow
                  key={model.id}
                  model={model}
                  selected={
                    selectedInstalled?.id === model.id ||
                    selectedModelId === model.id
                  }
                  running={engine.state === "ready" && engine.modelId === model.id}
                  onSelect={() => {
                    setSelection({ kind: "installed", id: model.id });
                    setSelectedModel(model.id);
                  }}
                />
              ))}
            </>
          ) : null}

          {remote.length > 0 ? (
            <>
              <div className="sticky top-0 z-10 flex h-7 items-center justify-between border-b border-line bg-canvas px-6 text-[10.5px] text-ink-3">
                <span>Hugging Face</span>
                <span className="font-mono">{remote.length}</span>
              </div>
              {remote.map((result) => (
                <HfRow
                  key={result.id}
                  result={result}
                  summary={result}
                  selected={selectedRepo === result.id}
                  onSelect={() => setSelection({ kind: "hf", repo: result.id })}
                />
              ))}
            </>
          ) : null}

          {searching ? (
            <div className="px-6 py-4 text-[11.5px] text-ink-3">
              {t("models.searching")}
            </div>
          ) : null}

          {filter === "installed" && installed.length === 0 ? (
            <div className="px-6 py-8 text-[12px] text-ink-3">
              {t("models.emptyLocal")}
            </div>
          ) : null}

          {filter !== "installed" &&
          query.trim().length >= 2 &&
          !searching &&
          remote.length === 0 &&
          installed.length === 0 ? (
            <div className="px-6 py-8 text-[12px] text-ink-3">
              {t("models.noResults")}
            </div>
          ) : null}
        </div>
      </div>

      {selection ? (
        <aside className="flex w-[352px] shrink-0 flex-col border-l border-line bg-surface-1">
          {selectedInstalled ? (
            <ModelDetail
              model={selectedInstalled}
              onDeleted={async () => {
                const list = await refresh();
                setSelection(null);
                if (!list.some((model) => model.id === selectedModelId)) {
                  setSelectedModel(null);
                }
              }}
            />
          ) : selectedRepo ? (
            <HfDetail
              repo={selectedRepo}
              summary={selectedSummary}
              onDownloaded={async (model) => {
                await refresh();
                setSelection({ kind: "installed", id: model.id });
                setSelectedModel(model.id);
              }}
            />
          ) : null}
        </aside>
      ) : null}
    </div>
  );
}
