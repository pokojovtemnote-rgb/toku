import { useConfirm } from "@/components/ConfirmProvider";
import { startModel } from "@/lib/startModel";
import { useEffect, useId, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { open } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, ChevronDown, Eye, Search } from "lucide-react";
import { displayName, formatBytes } from "@/app/models/format";
import { isLowQuantModel } from "@/app/models/HfDetail";
import { ModelBrandIcon } from "@/app/models/ModelBrandIcon";
import { presetById } from "@/app/providers/presets";
import type { ProviderProfile } from "@/ipc/contracts";
import { ipc, toAppError } from "@/ipc/client";
import { useModelName } from "@/app/models/useModelName";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { useUi } from "@/store/ui";

const FOOTER_BUTTON =
  "block w-full rounded px-2 py-1.5 text-left text-[11.5px] text-ink-2 hover:bg-surface-3 hover:text-ink disabled:opacity-50";

const SECTION_LABEL =
  "px-2 pb-1 pt-2 text-[9.5px] uppercase tracking-[0.08em] text-ink-3";

export function ModelSelector() {
  const t = useT();
  const confirm = useConfirm();
  const hintAt = useUi((s) => s.modelHintAt);
  const models = useUi((s) => s.models);
  const providers = useUi((s) => s.providers);
  const activeTarget = useUi((s) => s.activeTarget);
  const engineStatus = useUi((s) => s.engineStatus);
  const name = useModelName();
  const { setView, setModels, setSelectedModel, setActiveTarget, setEngineStatus } =
    useUi.getState();
  const [expanded, setExpanded] = useState(false);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState<
    { action: "start" | "stop"; id: string } | { action: "import" } | null
  >(null);
  const [error, setError] = useState<string | null>(null);
  const pickerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listId = useId();
  const reduced = useReducedMotion();

  const preset =
    activeTarget?.kind === "provider" ? presetById(activeTarget.preset) : null;
  const needle = query.trim().toLowerCase();
  const localModels = models.filter(
    (model) =>
      !needle ||
      displayName(model.name).toLowerCase().includes(needle) ||
      (model.quantization ?? "").toLowerCase().includes(needle),
  );
  const external = providers
    .map((profile) => ({
      profile,
      models: profile.enabledModels.filter(
        (id) => !needle || id.toLowerCase().includes(needle),
      ),
    }))
    .filter((group) => group.models.length > 0);

  useEffect(() => {
    if (!expanded) return;
    const onOutside = (event: PointerEvent) => {
      if (event.target instanceof Node && !pickerRef.current?.contains(event.target)) {
        setExpanded(false);
      }
    };
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      setExpanded(false);
      triggerRef.current?.focus();
    };
    window.addEventListener("pointerdown", onOutside, true);
    window.addEventListener("keydown", onEscape, true);
    return () => {
      window.removeEventListener("pointerdown", onOutside, true);
      window.removeEventListener("keydown", onEscape, true);
    };
  }, [expanded]);

  const showError = (cause: unknown) => {
    const failure = toAppError(cause);
    setError(
      failure.code === "engine_busy"
        ? `${failure.code}: ${failure.message}`
        : failure.message,
    );
  };

  const toggle = async () => {
    if (expanded) {
      setExpanded(false);
      return;
    }

    setExpanded(true);
    setQuery("");
    setError(null);
    if (models.length || loading || busy) return;
    setLoading(true);
    try {
      const list = await ipc.modelsList();
      if (!useUi.getState().models.length) setModels(list);
    } catch (cause) {
      showError(cause);
    } finally {
      setLoading(false);
    }
  };

  const start = async (id: string) => {
    if (busy) return;
    // The picker closes as soon as the model is chosen; the header shows the
    // engine state while it loads.
    setExpanded(false);
    const actual = await ipc.engineStatus().catch(() => null);
    const status = actual ?? useUi.getState().engineStatus;
    if (actual) setEngineStatus(actual);
    if (status.modelId === id && status.state === "ready") {
      setSelectedModel(id);
      setError(null);
      setExpanded(false);
      return;
    }
    if (status.modelId === id && status.state === "starting") return;

    setBusy({ action: "start", id });
    setError(null);
    try {
      const replacing = status.modelId !== id &&
        (status.state === "ready" || status.state === "starting" || status.state === "stopping");
      const next = await startModel(id, confirm, replacing ? async () => {
        setEngineStatus(await ipc.engineStop());
      } : undefined);
      if (!next) return;
      setSelectedModel(id);
      setEngineStatus(next);
      setExpanded(false);
    } catch (cause) {
      showError(cause);
      const current = await ipc.engineStatus().catch(() => null);
      if (current) setEngineStatus(current);
    } finally {
      setBusy(null);
    }
  };

  const chooseProvider = (profile: ProviderProfile, modelId: string) => {
    setActiveTarget({
      kind: "provider",
      providerId: profile.id,
      providerName: profile.name,
      preset: profile.preset,
      modelId,
      modelName: modelId,
      supportsVision: profile.supportsVision,
    });
    setExpanded(false);
  };

  const stop = async (id: string) => {
    if (busy) return;
    setBusy({ action: "stop", id });
    setError(null);
    try {
      setEngineStatus(await ipc.engineStop());
    } catch (cause) {
      showError(cause);
      const current = await ipc.engineStatus().catch(() => null);
      if (current) setEngineStatus(current);
    } finally {
      setBusy(null);
    }
  };

  const importLocal = async () => {
    if (busy) return;
    setBusy({ action: "import" });
    setError(null);
    try {
      const path = await open({
        multiple: false,
        filters: [{ name: "GGUF", extensions: ["gguf"] }],
      });
      if (typeof path !== "string") return;
      const imported = await ipc.modelsImport([path], null);
      const list = await ipc.modelsList();
      setModels(list);
      setSelectedModel(imported[0]?.id ?? list[0]?.id ?? null);
      setExpanded(false);
      triggerRef.current?.focus();
    } catch (cause) {
      showError(cause);
    } finally {
      setBusy(null);
    }
  };

  return (
    <div ref={pickerRef} className="relative min-w-0">
      {hintAt && !expanded ? (
        <motion.span
          key={hintAt}
          aria-hidden
          initial={{ opacity: 0.7, scale: 1 }}
          animate={{ opacity: 0, scale: 1.04 }}
          transition={{ duration: 0.55, ease: "easeOut" }}
          className="pointer-events-none absolute -inset-px rounded-md border border-accent-hover"
        />
      ) : null}
      <button
        ref={triggerRef}
        type="button"
        data-model-picker-trigger
        aria-expanded={expanded}
        aria-haspopup="listbox"
        aria-controls={expanded ? listId : undefined}
        onClick={toggle}
        className={cn(
          "flex h-7 max-w-full items-center gap-2 rounded-md border bg-surface-2 pl-2.5 pr-2",
          "text-[12px] transition-colors hover:border-line-strong hover:text-ink",
          expanded ? "border-accent-hover text-ink" : "border-line text-ink-2",
        )}
      >
        {preset ? (
          <preset.icon size={14} />
        ) : activeTarget?.kind === "local" ? (
          <ModelBrandIcon name={name ?? activeTarget.modelName} size={14} />
        ) : (
          <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-ink-3" />
        )}
        <span className="max-w-[190px] truncate">
          {name ?? t("shell.noModel")}
        </span>
        <ChevronDown size={12} strokeWidth={1.8} className="shrink-0 text-ink-3" />
      </button>

      <AnimatePresence>
        {expanded ? (
          <motion.div
            data-model-picker
            initial={reduced ? false : { opacity: 0, scale: 0.98 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={reduced ? undefined : { opacity: 0, scale: 0.98 }}
            transition={
              reduced ? { duration: 0 } : { type: "spring", stiffness: 440, damping: 32 }
            }
            className="absolute top-full left-1/2 z-30 mt-1.5 w-[340px] max-w-[calc(100vw-24px)] -translate-x-1/2 origin-top rounded-lg border border-line-strong bg-surface-1"
          >
            <div className="border-b border-line p-1.5">
              <label className="relative block h-7">
                <Search
                  size={12}
                  className="absolute left-2 top-1/2 -translate-y-1/2 text-ink-3"
                />
                <input
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder={t("shell.searchModels")}
                  aria-label={t("shell.searchModelsAria")}
                  className="h-7 w-full rounded border border-line bg-surface-2 pl-7 pr-2 text-[11.5px] text-ink outline-none focus:border-line-strong"
                />
              </label>
            </div>

            <div
              id={listId}
              role="listbox"
              aria-label={t("shell.nav.models")}
              aria-busy={loading}
              className="max-h-[min(340px,52vh)] overflow-y-auto p-1"
            >
              <div className={SECTION_LABEL}>{t("shell.localModels")}</div>
              {localModels.length === 0 ? (
                <p className="px-2 py-2 text-[11.5px] text-ink-3">
                  {loading
                    ? t("common.loading")
                    : models.length === 0
                      ? t("shell.noInstalledModels")
                      : t("shell.noResults")}
                </p>
              ) : null}
              {localModels.map((model) => {
                const running =
                  engineStatus.state === "ready" && engineStatus.modelId === model.id;
                const starting = busy?.action === "start" && busy.id === model.id;
                const stopping = busy?.action === "stop" && busy.id === model.id;
                const active =
                  activeTarget?.kind === "local" && activeTarget.modelId === model.id;
                return (
                  <div
                    key={model.id}
                    role="presentation"
                    data-model-option={model.id}
                    className={cn(
                      "flex min-w-0 items-center rounded hover:bg-surface-2 focus-within:bg-surface-2",
                      active && "bg-surface-2",
                    )}
                  >
                    <button
                      type="button"
                      role="option"
                      aria-selected={active}
                      disabled={busy !== null}
                      onClick={() => start(model.id)}
                      className="flex min-w-0 flex-1 items-center gap-2 rounded px-2 py-1.5 text-left"
                    >
                      <ModelBrandIcon name={model.sourceRepo ?? model.name} size={16} />
                      <span className="min-w-0 flex-1">
                        <span className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate text-[12px] text-ink">
                            {displayName(model.name)}
                          </span>
                          {isLowQuantModel(model) ? (
                            <span
                              title={t("models.lowQuant")}
                              aria-label={t("models.lowQuant")}
                              className="inline-grid h-3.5 w-3.5 shrink-0 place-items-center rounded border border-[#F59E0B]/40 bg-[#F59E0B]/10 text-[#F59E0B]"
                            >
                              <AlertTriangle size={8} strokeWidth={2.2} />
                            </span>
                          ) : null}
                        </span>
                        <span className="block truncate font-mono text-[10px] text-ink-3">
                          {model.quantization ?? "GGUF"} · {formatBytes(model.sizeBytes)}
                        </span>
                      </span>
                      {model.mmprojPath ? (
                        <span
                          className="grid h-4 w-4 shrink-0 place-items-center rounded border border-line text-ink-2"
                          title={t("shell.vision")}
                          aria-label={t("shell.vision")}
                        >
                          <Eye size={9} strokeWidth={2} />
                        </span>
                      ) : null}
                      {starting ? (
                        <span
                          role="status"
                          className="shrink-0 whitespace-nowrap text-[10.5px] text-ink-2"
                        >
                          {t("shell.starting")}
                        </span>
                      ) : null}
                      {running ? (
                        <span
                          aria-label={t("shell.engineRunning")}
                          className="h-1.5 w-1.5 shrink-0 rounded-full bg-green-500"
                        />
                      ) : null}
                    </button>
                    {running ? (
                      <button
                        type="button"
                        data-model-stop
                        disabled={busy !== null}
                        onClick={() => stop(model.id)}
                        className="mr-1.5 shrink-0 rounded border border-line px-1.5 py-0.5 text-[10.5px] text-ink-2 hover:bg-surface-3 hover:text-ink disabled:opacity-50"
                      >
                        {stopping ? t("shell.stopping") : t("shell.stop")}
                      </button>
                    ) : null}
                  </div>
                );
              })}

              <div className={cn(SECTION_LABEL, "mt-1 border-t border-line pt-2")}>
                {t("shell.externalApi")}
              </div>
              {external.length === 0 ? (
                <p className="px-2 py-2 text-[11.5px] text-ink-3">
                  {providers.length === 0
                    ? t("shell.connectProvider")
                    : t("shell.noSelectedModels")}
                </p>
              ) : null}
              {external.map(({ profile, models: providerModels }) => {
                const ProviderIcon = presetById(profile.preset).icon;
                return (
                  <div key={profile.id} className="mb-1">
                    <div className="flex items-center gap-1.5 px-2 pb-0.5 pt-1 text-[10px] text-ink-3">
                      <ProviderIcon size={11} />
                      <span className="truncate">{profile.name}</span>
                    </div>
                    {providerModels.map((modelId) => {
                      const active =
                        activeTarget?.kind === "provider" &&
                        activeTarget.providerId === profile.id &&
                        activeTarget.modelId === modelId;
                      return (
                        <button
                          key={modelId}
                          type="button"
                          role="option"
                          aria-selected={active}
                          onClick={() => chooseProvider(profile, modelId)}
                          data-provider-option={`${profile.id}:${modelId}`}
                          className={cn(
                            "flex h-8 w-full items-center gap-2 rounded px-2 text-left text-[11.5px] transition-colors hover:bg-surface-2",
                            active ? "bg-surface-2 text-ink" : "text-ink-2",
                          )}
                        >
                          <span className="h-1 w-1 shrink-0 rounded-full bg-[#34D399]" />
                          <span className="min-w-0 flex-1 truncate font-mono text-[10.5px]">
                            {modelId}
                          </span>
                          {profile.supportsVision ? (
                            <span
                              className="grid h-4 w-4 shrink-0 place-items-center rounded border border-line text-ink-3"
                              title={t("shell.vision")}
                              aria-label={t("shell.vision")}
                            >
                              <Eye size={9} strokeWidth={2} />
                            </span>
                          ) : null}
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>

            {error ? (
              <p
                role="alert"
                className="px-3 pb-2 text-[11px] leading-snug break-words text-[#DC2626]"
              >
                {error}
              </p>
            ) : null}
            <div className="border-t border-line p-1">
              <button
                type="button"
                data-model-catalog
                onClick={() => {
                  setView("models");
                  setExpanded(false);
                  triggerRef.current?.focus();
                }}
                className={FOOTER_BUTTON}
              >
                {t("shell.openCatalog")}
              </button>
              <button
                type="button"
                data-model-import
                disabled={busy !== null}
                onClick={importLocal}
                className={FOOTER_BUTTON}
              >
                {t("shell.importLocal")}
              </button>
            </div>
          </motion.div>
        ) : null}
      </AnimatePresence>
    </div>
  );
}
