import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  Check,
  ChevronRight,
  Eye,
  EyeOff,
  Loader2,
  Plus,
  Search,
  Trash2,
  X,
} from "lucide-react";
import type {
  ProviderModel,
  ProviderProfile,
  ProviderProtocol,
} from "@/ipc/contracts";
import { ipc, toAppError } from "@/ipc/client";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";
import { useUi } from "@/store/ui";
import { PROVIDER_PRESETS, type ProviderPreset } from "@/app/providers/presets";

function ProviderIcon({
  preset,
  size = 18,
}: {
  preset: ProviderPreset;
  size?: number;
}) {
  const Icon = preset.icon;
  return <Icon size={size} />;
}

function ProviderDialog({
  preset,
  profile,
  onClose,
  onSaved,
}: {
  preset: ProviderPreset;
  profile: ProviderProfile | null;
  onClose: () => void;
  onSaved: (profile: ProviderProfile | null) => void;
}) {
  const t = useT();
  const presetName = preset.labelKey ? t(preset.labelKey) : preset.name;
  const [name, setName] = useState(profile?.name ?? presetName);
  const [baseUrl, setBaseUrl] = useState(profile?.baseUrl ?? preset.baseUrl);
  const [protocol, setProtocol] = useState<ProviderProtocol>(
    profile?.protocol ?? preset.protocol,
  );
  const [apiKey, setApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [enabled, setEnabled] = useState<string[]>(profile?.enabledModels ?? []);
  const [supportsVision, setSupportsVision] = useState(
    profile?.supportsVision ?? false,
  );
  const [models, setModels] = useState<ProviderModel[]>([]);
  const [query, setQuery] = useState("");
  const [manual, setManual] = useState("");
  const [testing, setTesting] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const [tested, setTested] = useState(Boolean(profile));
  const nameRef = useRef<HTMLInputElement>(null);

  const hasStoredKey = profile?.hasKey ?? false;
  const needsKey = !preset.keyless;

  const visibleModels = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return models.filter(
      (model) =>
        !needle ||
        model.id.toLowerCase().includes(needle) ||
        model.name.toLowerCase().includes(needle),
    );
  }, [models, query]);

  const test = async () => {
    setTesting(true);
    setError(null);
    setWarning(null);
    try {
      const result = await ipc.providerTest({
        providerId: profile?.id ?? null,
        preset: preset.id,
        baseUrl: baseUrl.trim(),
        protocol,
        apiKey: apiKey.trim() ? apiKey.trim() : null,
      });
      setModels(result.models);
      setWarning(result.warning);
      setTested(true);
      if (result.models.length === 0) {
        setWarning(
          result.warning ??
            t("providers.error.noModels"),
        );
      }
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setTesting(false);
    }
  };

  const toggle = (id: string) => {
    setEnabled((current) =>
      current.includes(id)
        ? current.filter((item) => item !== id)
        : [...current, id],
    );
  };

  const selectAll = () => {
    if (visibleModels.length === 0) return;
    setEnabled((current) => {
      const next = new Set(current);
      for (const model of visibleModels) next.add(model.id);
      return [...next];
    });
  };

  const resetSelection = () => setEnabled([]);

  const addManual = () => {
    const id = manual.trim();
    if (!id) return;
    if (!enabled.includes(id)) setEnabled((current) => [...current, id]);
    if (!models.some((model) => model.id === id)) {
      setModels((current) => [...current, { id, name: id }]);
    }
    setManual("");
  };

  const save = async () => {
    if (!baseUrl.trim()) {
      setError(t("providers.error.baseUrl"));
      return;
    }
    if (needsKey && !apiKey.trim() && !hasStoredKey && !preset.keyless) {
      setError(t("providers.error.apiKey"));
      return;
    }
    setSaving(true);
    setError(null);
    try {
      const saved = await ipc.providerSave({
        id: profile?.id ?? null,
        preset: preset.id,
        name: name.trim() || presetName,
        baseUrl: baseUrl.trim().replace(/\/+$/, ""),
        protocol,
        apiKey: apiKey.trim() ? apiKey.trim() : null,
        enabledModels: enabled,
        supportsVision,
      });
      onSaved(saved);
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    if (!profile) return;
    setSaving(true);
    setError(null);
    try {
      await ipc.providerDelete(profile.id);
      onSaved(null);
    } catch (cause) {
      setError(toAppError(cause).message);
      setSaving(false);
    }
  };

  useEffect(() => {
    nameRef.current?.focus();
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  return (
    <motion.div
      className="fixed inset-0 z-[70] flex items-start justify-center overflow-y-auto bg-black/60 px-4 py-10"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
      data-provider-dialog
    >
      <motion.div
        initial={{ opacity: 0, scale: 0.985, y: 8 }}
        animate={{ opacity: 1, scale: 1, y: 0 }}
        transition={spring}
        className="w-full max-w-[560px] rounded-lg border border-line-strong bg-surface-1"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="flex items-center gap-2.5 border-b border-line px-4 py-3">
          <span className="grid h-8 w-8 place-items-center rounded-md border border-line bg-surface-2 text-ink">
            <ProviderIcon preset={preset} size={18} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="truncate text-[13px] text-ink">{presetName}</div>
            <div className="truncate text-[10.5px] text-ink-3">
              {protocol === "anthropic" ? "Anthropic Messages API" : "OpenAI-compatible API"}
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("common.close")}
            className="grid h-6 w-6 place-items-center rounded text-ink-3 hover:bg-surface-3 hover:text-ink"
          >
            <X size={14} />
          </button>
        </div>

        <div className="space-y-4 px-4 py-4">
          <label className="block">
            <span className="text-[11px] text-ink-3">{t("common.name")}</span>
            <input
              ref={nameRef}
              value={name}
              aria-label={t("providers.dialog.nameAria")}
              onChange={(event) => setName(event.target.value)}
              className="mt-1 h-8 w-full rounded border border-line bg-surface-2 px-2.5 text-[12px] text-ink outline-none focus:border-line-strong"
            />
          </label>

          <label className="block">
            <span className="text-[11px] text-ink-3">Base URL</span>
            <input
              value={baseUrl}
              aria-label="Base URL"
              onChange={(event) => setBaseUrl(event.target.value)}
              spellCheck={false}
              className="mt-1 h-8 w-full rounded border border-line bg-surface-2 px-2.5 font-mono text-[11px] text-ink outline-none focus:border-line-strong"
            />
          </label>

          {preset.id === "custom" ? (
            <div>
              <span className="text-[11px] text-ink-3">
                {t("providers.dialog.protocol")}
              </span>
              <div className="mt-1 inline-flex h-8 items-center gap-0.5 rounded-md border border-line bg-surface-2 p-0.5">
                {(["openai", "anthropic"] as const).map((value) => (
                  <button
                    key={value}
                    type="button"
                    onClick={() => setProtocol(value)}
                    aria-pressed={protocol === value}
                    className={cn(
                      "h-7 rounded px-2.5 text-[11px] transition-colors",
                      protocol === value
                        ? "bg-surface-3 text-ink"
                        : "text-ink-3 hover:text-ink-2",
                    )}
                  >
                    {value === "openai" ? "OpenAI-compatible" : "Anthropic"}
                  </button>
                ))}
              </div>
            </div>
          ) : null}

          <label className="block">
            <span className="text-[11px] text-ink-3">
              {t("providers.dialog.apiKey")}
              {needsKey ? "" : t("providers.dialog.optionalSuffix")}
            </span>
            <div className="relative mt-1">
              <input
                type={showKey ? "text" : "password"}
                value={apiKey}
                aria-label={t("providers.dialog.apiKey")}
                onChange={(event) => setApiKey(event.target.value)}
                placeholder={
                  hasStoredKey
                    ? t("providers.dialog.keyStored")
                    : needsKey
                      ? "sk-…"
                      : t("providers.dialog.keyNotRequired")
                }
                autoComplete="off"
                spellCheck={false}
                className="h-8 w-full rounded border border-line bg-surface-2 px-2.5 pr-8 font-mono text-[11px] text-ink outline-none focus:border-line-strong"
              />
              <button
                type="button"
                onClick={() => setShowKey((value) => !value)}
                aria-label={
                  showKey
                    ? t("providers.dialog.hideKey")
                    : t("providers.dialog.showKey")
                }
                className="absolute right-1 top-1 grid h-6 w-6 place-items-center rounded text-ink-3 hover:text-ink"
              >
                {showKey ? <EyeOff size={12} /> : <Eye size={12} />}
              </button>
            </div>
            <span className="mt-1 block text-[10px] leading-relaxed text-ink-3">
              {t("providers.dialog.keyNote")}
            </span>
          </label>

          <div className="flex items-center justify-between gap-2 border-t border-line pt-3">
            <button
              type="button"
              data-provider-test
              onClick={() => void test()}
              disabled={testing || !baseUrl.trim()}
              className="flex h-7 items-center gap-1.5 rounded border border-line bg-surface-2 px-2.5 text-[11px] text-ink-2 transition-colors hover:border-line-strong hover:text-ink disabled:opacity-50"
            >
              {testing ? (
                <Loader2 size={12} className="animate-spin" />
              ) : null}
              {testing ? t("providers.dialog.testing") : t("providers.dialog.test")}
            </button>
            <div className="flex min-w-0 items-center gap-1.5">
              <button
                type="button"
                data-provider-select-all
                onClick={selectAll}
                disabled={visibleModels.length === 0}
                className="h-6 rounded border border-line px-1.5 text-[10px] text-ink-3 transition-colors hover:border-line-strong hover:text-ink disabled:opacity-40"
              >
                {t("providers.dialog.selectAll")}
              </button>
              <button
                type="button"
                data-provider-reset
                onClick={resetSelection}
                disabled={enabled.length === 0}
                className="h-6 rounded border border-line px-1.5 text-[10px] text-ink-3 transition-colors hover:border-line-strong hover:text-ink disabled:opacity-40"
              >
                {t("providers.dialog.reset")}
              </button>
              <span className="font-mono text-[10px] text-ink-3">
                {t("providers.dialog.selected", { n: enabled.length })}
              </span>
            </div>
          </div>

          {error ? (
            <div className="rounded border border-[#DC2626]/30 bg-[#DC2626]/5 px-2.5 py-2 text-[11px] text-[#F87171]">
              {error}
            </div>
          ) : null}
          {warning ? (
            <div className="rounded border border-[#D97706]/30 bg-[#D97706]/5 px-2.5 py-2 text-[11px] text-[#FBBF24]">
              {warning}
            </div>
          ) : null}

          {tested ? (
            <div className="border-t border-line pt-3">
              <div className="flex items-center gap-2">
                <label className="relative h-7 min-w-0 flex-1">
                  <Search
                    size={12}
                    className="absolute left-2 top-1/2 -translate-y-1/2 text-ink-3"
                  />
                  <input
                    value={query}
                    onChange={(event) => setQuery(event.target.value)}
                    placeholder={t("providers.dialog.searchModels")}
                    className="h-7 w-full rounded border border-line bg-surface-2 pl-7 pr-2 text-[11px] text-ink outline-none focus:border-line-strong"
                  />
                </label>
                <button
                  type="button"
                  onClick={() => setSupportsVision((value) => !value)}
                  aria-pressed={supportsVision}
                  className={cn(
                    "h-7 shrink-0 rounded border px-2 text-[10.5px] transition-colors",
                    supportsVision
                      ? "border-line-strong bg-surface-3 text-ink"
                      : "border-line text-ink-3 hover:text-ink",
                  )}
                >
                  Vision
                </button>
              </div>

              <div className="mt-2 max-h-[180px] overflow-y-auto rounded border border-line">
                {visibleModels.length === 0 ? (
                  <div className="px-2.5 py-3 text-[11px] text-ink-3">
                    {t("providers.dialog.noModels")}
                  </div>
                ) : (
                  visibleModels.map((model) => {
                    const active = enabled.includes(model.id);
                    return (
                      <button
                        key={model.id}
                        type="button"
                        onClick={() => toggle(model.id)}
                        className="flex h-7 w-full items-center gap-2 border-b border-line px-2.5 text-left last:border-b-0 hover:bg-surface-2"
                      >
                        <span
                          className={cn(
                            "grid h-3.5 w-3.5 shrink-0 place-items-center rounded-sm border",
                            active
                              ? "border-accent bg-accent text-white"
                              : "border-line-strong",
                          )}
                        >
                          {active ? <Check size={9} strokeWidth={3} /> : null}
                        </span>
                        <span className="min-w-0 flex-1 truncate font-mono text-[10.5px] text-ink-2">
                          {model.id}
                        </span>
                      </button>
                    );
                  })
                )}
              </div>

              <div className="mt-2 flex items-center gap-1.5">
                <input
                  value={manual}
                  onChange={(event) => setManual(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      event.preventDefault();
                      addManual();
                    }
                  }}
                  placeholder={t("providers.dialog.manualPlaceholder")}
                  spellCheck={false}
                  className="h-7 min-w-0 flex-1 rounded border border-line bg-surface-2 px-2 font-mono text-[10.5px] text-ink outline-none focus:border-line-strong"
                />
                <button
                  type="button"
                  onClick={addManual}
                  disabled={!manual.trim()}
                  className="grid h-7 w-7 place-items-center rounded border border-line text-ink-3 hover:text-ink disabled:opacity-40"
                  aria-label={t("providers.dialog.addModel")}
                >
                  <Plus size={12} />
                </button>
              </div>

              {enabled.length > 0 ? (
                <div className="mt-2 flex max-h-48 flex-wrap gap-1 overflow-y-auto pr-0.5">
                  {enabled.map((id) => (
                    <span
                      key={id}
                      className="flex h-5 items-center gap-1 rounded border border-line bg-surface-2 px-1.5 font-mono text-[9.5px] text-ink-2"
                    >
                      {id}
                      <button
                        type="button"
                        onClick={() => toggle(id)}
                        aria-label={t("providers.dialog.removeModel", { id })}
                        className="text-ink-3 hover:text-ink"
                      >
                        <X size={9} />
                      </button>
                    </span>
                  ))}
                </div>
              ) : null}
            </div>
          ) : null}
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-line px-4 py-3">
          {profile ? (
            <button
              type="button"
              onClick={() => void remove()}
              disabled={saving}
              className="flex h-7 items-center gap-1.5 rounded px-2 text-[11px] text-[#F87171] transition-colors hover:bg-[#DC2626]/10 disabled:opacity-50"
            >
              <Trash2 size={12} />
              {t("providers.dialog.disconnect")}
            </button>
          ) : (
            <span />
          )}
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={onClose}
              className="h-7 rounded px-2.5 text-[11px] text-ink-3 hover:text-ink"
            >
              {t("common.cancel")}
            </button>
            <button
              type="button"
              onClick={() => void save()}
              disabled={saving}
              className="h-7 rounded bg-accent px-3 text-[11px] text-white transition-colors hover:bg-accent-hover disabled:opacity-60"
            >
              {saving ? t("common.saving") : t("common.save")}
            </button>
          </div>
        </div>
      </motion.div>
    </motion.div>
  );
}

export function ProviderCatalog() {
  const providers = useUi((s) => s.providers);
  const upsertProvider = useUi((s) => s.upsertProvider);
  const removeProvider = useUi((s) => s.removeProvider);
  const refreshProviders = useUi((s) => s.refreshProviders);
  const [selected, setSelected] = useState<{
    preset: ProviderPreset;
    profile: ProviderProfile | null;
  } | null>(null);
  const t = useT();

  useEffect(() => {
    void refreshProviders();
  }, [refreshProviders]);

  const connected = PROVIDER_PRESETS.map((preset) => ({
    preset,
    profile: providers.find((profile) => profile.preset === preset.id) ?? null,
  })).filter((item) => item.profile);

  return (
    <div data-provider-catalog>
      {connected.length > 0 ? (
        <div className="mb-4">
          <div className="mb-1.5 text-[10px] uppercase tracking-[0.08em] text-ink-3">
            {t("providers.connected")}
          </div>
          <div className="rounded-md border border-line">
            {connected.map(({ preset, profile }) => (
              <button
                key={profile!.id}
                type="button"
                data-provider-profile={profile!.id}
                onClick={() => setSelected({ preset, profile })}
                className="flex h-11 w-full items-center gap-2.5 border-b border-line px-3 text-left last:border-b-0 hover:bg-surface-2"
              >
                <ProviderIcon preset={preset} size={17} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-[12px] text-ink">
                    {profile!.name}
                  </span>
                  <span className="block truncate font-mono text-[9.5px] text-ink-3">
                    {profile!.baseUrl}
                  </span>
                </span>
                <span className="flex shrink-0 items-center gap-1.5 text-[10.5px] text-ink-3">
                  <span
                    className={cn(
                      "h-1.5 w-1.5 rounded-full",
                      profile!.hasKey || preset.keyless ? "bg-[#34D399]" : "bg-[#FBBF24]",
                    )}
                  />
                  {t("providers.modelsCount", {
                    n: profile!.enabledModels.length,
                  })}
                </span>
                <ChevronRight size={13} className="shrink-0 text-ink-3" />
              </button>
            ))}
          </div>
        </div>
      ) : null}

      <div className="mb-1.5 text-[10px] uppercase tracking-[0.08em] text-ink-3">
        {t("providers.catalog")}
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        {PROVIDER_PRESETS.filter(
          (preset) => !providers.some((profile) => profile.preset === preset.id),
        ).map((preset) => (
          <button
            key={preset.id}
            type="button"
            data-provider-preset={preset.id}
            onClick={() => setSelected({ preset, profile: null })}
            className="flex h-12 items-center gap-2.5 rounded-md border border-line bg-surface-1 px-3 text-left transition-colors hover:border-line-strong hover:bg-surface-2"
          >
            <span className="text-ink-2">
              <ProviderIcon preset={preset} size={18} />
            </span>
            <span className="min-w-0 flex-1">
              <span className="block truncate text-[11.5px] text-ink-2">
                {preset.labelKey ? t(preset.labelKey) : preset.name}
              </span>
              <span className="block truncate text-[9.5px] text-ink-3">
                {preset.protocol === "anthropic" ? "Anthropic" : "OpenAI-compatible"}
              </span>
            </span>
            <Plus size={12} className="shrink-0 text-ink-3" />
          </button>
        ))}
      </div>

      <p className="mt-2 text-[10.5px] leading-relaxed text-ink-3">
        {t("providers.footer")}
      </p>

      <AnimatePresence>
        {selected ? (
          <ProviderDialog
            preset={selected.preset}
            profile={selected.profile}
            onClose={() => setSelected(null)}
            onSaved={(saved) => {
              if (saved) {
                upsertProvider(saved);
              } else if (selected.profile) {
                removeProvider(selected.profile.id);
              }
              setSelected(null);
              void refreshProviders();
            }}
          />
        ) : null}
      </AnimatePresence>
    </div>
  );
}
