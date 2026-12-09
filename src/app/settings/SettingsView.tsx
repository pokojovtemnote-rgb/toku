import { useEffect, useState } from "react";
import { motion } from "framer-motion";
import { Select } from "@/components/Select";
import { EnginePanel } from "@/features/engine/EnginePanel";
import { HardwarePanel } from "@/features/hardware/HardwarePanel";
import { McpSettings } from "@/features/mcp/McpSettings";
import { ProviderCatalog } from "@/features/providers/ProviderCatalog";
import { ipc, toAppError } from "@/ipc/client";
import type { AppInfo, Settings, UiScale } from "@/ipc/contracts";
import { detectLocale, useT } from "@/i18n";
import type { TKey } from "@/i18n";
import { APP_VERSION } from "@/lib/appVersion";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";
import { useUi } from "@/store/ui";

const CONTEXT_OPTIONS: Array<number | null> = [null, 4096, 8192, 16384, 32768, 65536];

const BACKENDS: Array<{ value: string; label?: string; labelKey?: TKey }> = [
  { value: "", labelKey: "common.auto" },
  { value: "cuda", label: "CUDA" },
  { value: "vulkan", label: "Vulkan" },
  { value: "metal", label: "Metal" },
  { value: "cpu", label: "CPU" },
];

const SEARCH_PROVIDERS: Array<{ value: string; label?: string; labelKey?: TKey }> = [
  { value: "duckduckgo", label: "DuckDuckGo" },
  { value: "searxng", labelKey: "settings.searchProvider.searxng" },
];

const UI_SCALES: Array<{ value: UiScale; labelKey: TKey }> = [
  { value: "compact", labelKey: "settings.uiScale.compact" },
  { value: "normal", labelKey: "settings.uiScale.normal" },
  { value: "large", labelKey: "settings.uiScale.large" },
];

function Row({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-6 border-b border-line py-3">
      <div className="min-w-0">
        <div className="text-[12.5px] text-ink">{title}</div>
        <div className="mt-0.5 text-[11.5px] text-ink-3">{description}</div>
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="mt-6">
      <h2 className="text-[11px] font-medium text-ink-3">{title}</h2>
      <div className="mt-1.5 border-t border-line">{children}</div>
    </section>
  );
}

export function SettingsView() {
  const settings = useUi((s) => s.settings);
  const setSettings = useUi((s) => s.setSettings);
  const hardware = useUi((s) => s.hardware);
  const language = useUi((s) => s.settings.language) ?? detectLocale();
  const t = useT();
  const backendOptions = BACKENDS.map((item) => ({
    value: item.value,
    label: item.labelKey ? t(item.labelKey) : (item.label ?? item.value),
  }));
  const searchProviderOptions = SEARCH_PROVIDERS.map((item) => ({
    value: item.value,
    label: item.labelKey ? t(item.labelKey) : (item.label ?? item.value),
  }));
  const scaleOptions = UI_SCALES.map((item) => ({
    value: item.value,
    label: t(item.labelKey),
  }));
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [token, setToken] = useState("");
  const [tokenSaved, setTokenSaved] = useState(false);
  const [tokenError, setTokenError] = useState<string | null>(null);
  const [searxngUrl, setSearxngUrl] = useState("");
  const [searchSaved, setSearchSaved] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    ipc
      .searchSettingsGet()
      .then((url) => {
        if (alive) setSearxngUrl(url ?? "");
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    ipc
      .hfTokenStatus()
      .then((saved) => {
        if (alive) setTokenSaved(saved);
      })
      .catch(() => {
        /* Keyring may be unavailable on minimal Linux setups. */
      });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    ipc
      .appInfo()
      .then((value) => {
        if (alive) setInfo(value);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, []);

  const save = (patch: Partial<Settings>) => {
    const previous = settings;
    const next = { ...settings, ...patch };
    setSettings(next);
    ipc.settingsSet(next).then(setSettings).catch(() => setSettings(previous));
  };

  const saveToken = async () => {
    const value = token.trim();
    if (!value) {
      setTokenError(t("settings.hf.emptyError"));
      return;
    }
    try {
      await ipc.hfTokenSet(value);
      setToken("");
      setTokenSaved(true);
      setTokenError(null);
    } catch (cause) {
      setTokenError(toAppError(cause).message);
    }
  };

  const removeToken = async () => {
    try {
      await ipc.hfTokenSet(null);
      setTokenSaved(false);
      setToken("");
      setTokenError(null);
    } catch (cause) {
      setTokenError(toAppError(cause).message);
    }
  };

  const saveSearch = async () => {
    try {
      await ipc.searchSettingsSet(searxngUrl.trim() || null);
      setSearchSaved(true);
      setSearchError(null);
    } catch (cause) {
      setSearchError(toAppError(cause).message);
    }
  };

  const searxngConfigured = searxngUrl.trim().length > 0;
  // Until the user picks a provider, show what actually runs: SearXNG when a
  // base URL is stored, DuckDuckGo otherwise.
  const storedProvider =
    settings.webProvider === "searxng" && !searxngConfigured
      ? "duckduckgo"
      : settings.webProvider;
  const webProvider = storedProvider ?? (searxngConfigured ? "searxng" : "duckduckgo");
  const changeProvider = (value: string) => {
    save({ webProvider: value });
    if (value !== "searxng" && searxngUrl) {
      setSearxngUrl("");
      setSearchSaved(false);
      void ipc.searchSettingsSet(null).catch(() => undefined);
    }
  };

  return (
    <div className="h-full overflow-y-auto">
      <div className="max-w-[840px] px-6 py-6">
        <h1 className="text-[15px] font-medium tracking-[-0.01em] text-ink">
          {t("settings.title")}
        </h1>

        <Section title={t("settings.section.general")}>
          <Row
            title={t("settings.language.title")}
            description={t("settings.language.desc")}
          >
            <div className="flex items-center gap-0.5 rounded-md border border-line bg-surface-1 p-0.5">
              {(["en", "ru"] as const).map((value) => {
                const active = language === value;
                return (
                  <button
                    key={value}
                    type="button"
                    onClick={() => save({ language: value })}
                    aria-pressed={active}
                    className={cn(
                      "rounded px-2.5 py-1 text-[11.5px] transition-colors",
                      active ? "bg-ink text-bg" : "text-ink-3 hover:text-ink-2",
                    )}
                  >
                    {value === "en"
                      ? t("settings.language.english")
                      : t("settings.language.russian")}
                  </button>
                );
              })}
            </div>
          </Row>
        </Section>

        <Section title={t("settings.section.model")}>
          <Row
            title={t("settings.ctx.title")}
            description={t("settings.ctx.desc")}
          >
            <div className="flex items-center gap-0.5 rounded-md border border-line bg-surface-1 p-0.5">
              {CONTEXT_OPTIONS.map((value) => {
                const active = settings.ctxLimit === value;
                return (
                  <button
                    key={String(value)}
                    type="button"
                    onClick={() => save({ ctxLimit: value })}
                    aria-pressed={active}
                    className={cn(
                      "relative h-6 rounded px-2 font-mono text-[11px] transition-colors",
                      active ? "text-ink" : "text-ink-3 hover:text-ink-2",
                    )}
                  >
                    {active ? (
                      <motion.span
                        layoutId="settings-context"
                        transition={spring}
                        className="absolute inset-0 rounded bg-surface-3"
                      />
                    ) : null}
                    <span className="relative">
                      {value === null ? t("common.auto") : `${value / 1024}K`}
                    </span>
                  </button>
                );
              })}
            </div>
          </Row>

          <Row
            title={t("settings.backend.title")}
            description={t("settings.backend.desc")}
          >
            <Select
              value={settings.preferredBackend ?? ""}
              options={backendOptions}
              onChange={(value) => save({ preferredBackend: value || null })}
              label={t("settings.backend.title")}
              className="w-[132px]"
            />
          </Row>
        </Section>

        <Section title={t("settings.section.search")}>
          <Row
            title={t("settings.searchProvider.title")}
            description={t("settings.searchProvider.desc")}
          >
            <Select
              value={webProvider}
              options={searchProviderOptions}
              onChange={changeProvider}
              label={t("settings.searchProvider.label")}
              className="w-[178px]"
            />
          </Row>
          {webProvider === "searxng" ? (
            <div className="border-b border-line py-3">
              <div className="text-[12.5px] text-ink">
                {t("settings.searxng.title")}
              </div>
              <div className="mt-0.5 text-[11.5px] leading-relaxed text-ink-3">
                {t("settings.searxng.desc")}
              </div>
              <div className="mt-2 flex items-center gap-1.5">
                <input
                  value={searxngUrl}
                  spellCheck={false}
                  placeholder="https://searx.example.com"
                  aria-label={t("settings.searxng.title")}
                  onChange={(event) => {
                    setSearxngUrl(event.target.value);
                    setSearchSaved(false);
                  }}
                  className="h-7 min-w-0 flex-1 rounded border border-line bg-surface-2 px-2 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
                />
                <button
                  type="button"
                  onClick={() => void saveSearch()}
                  className="h-7 rounded border border-line px-2 text-[11px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                >
                  {searchSaved ? t("common.saved") : t("common.save")}
                </button>
              </div>
              {searchError ? (
                <p className="mt-1.5 text-[11px] text-[#F87171]">{searchError}</p>
              ) : null}
            </div>
          ) : null}
        </Section>

        <Section title={t("settings.section.providers")}>
          <ProviderCatalog />
        </Section>

        <Section title={t("settings.section.mcp")}>
          <McpSettings />
        </Section>

        <Section title={t("settings.section.hf")}>
          <div className="border-b border-line py-3">
            <div className="flex items-center justify-between gap-6">
              <div className="min-w-0">
                <div className="text-[12.5px] text-ink">
                  {t("settings.hf.title")}
                </div>
                <div className="mt-0.5 text-[11.5px] leading-relaxed text-ink-3">
                  {t("settings.hf.desc")}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <input
                  type="password"
                  value={token}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={
                    tokenSaved
                      ? t("settings.hf.savedPlaceholder")
                      : "hf_…"
                  }
                  aria-label={t("settings.hf.aria")}
                  onChange={(event) => setToken(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      void saveToken();
                    }
                  }}
                  className="h-7 w-[176px] rounded border border-line bg-surface-2 px-2 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
                />
                <button
                  type="button"
                  onClick={() => void saveToken()}
                  className="h-7 rounded border border-line px-2 text-[11px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
                >
                  {t("common.save")}
                </button>
                {tokenSaved ? (
                  <button
                    type="button"
                    onClick={() => void removeToken()}
                    className="h-7 rounded px-2 text-[11px] text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
                  >
                    {t("common.delete")}
                  </button>
                ) : null}
              </div>
            </div>
            {tokenError ? (
              <p className="mt-1.5 text-[11px] text-[#F87171]">{tokenError}</p>
            ) : null}
          </div>
        </Section>

        <Section title={t("settings.section.interface")}>
          <Row
            title={t("settings.uiScale.title")}
            description={t("settings.uiScale.desc")}
          >
            <div className="flex items-center gap-0.5 rounded-md border border-line bg-surface-1 p-0.5">
              {scaleOptions.map((option) => {
                const active = (settings.uiScale ?? "normal") === option.value;
                return (
                  <button
                    key={option.value}
                    type="button"
                    onClick={() => save({ uiScale: option.value })}
                    aria-pressed={active}
                    className={cn(
                      "relative h-6 rounded px-2 text-[11px] transition-colors",
                      active ? "text-ink" : "text-ink-3 hover:text-ink-2",
                    )}
                  >
                    {active ? (
                      <motion.span
                        layoutId="settings-scale"
                        transition={spring}
                        className="absolute inset-0 rounded bg-surface-3"
                      />
                    ) : null}
                    <span className="relative">{option.label}</span>
                  </button>
                );
              })}
            </div>
          </Row>
        </Section>

        <Section title={t("settings.section.onboarding")}>
          <Row
            title={t("settings.onboarding.title")}
            description={t("settings.onboarding.desc")}
          >
            <button
              type="button"
              onClick={() => save({ onboardingCompleted: false })}
              className="h-7 rounded border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
            >
              {t("settings.onboarding.show")}
            </button>
          </Row>
        </Section>

        <Section title={t("settings.section.hardware")}>
          <HardwarePanel report={hardware} />
        </Section>

        <Section title={t("settings.section.engine")}>
          <EnginePanel />
        </Section>

        <Section title={t("settings.section.about")}>
          <div className="flex items-center justify-between gap-6 border-b border-line py-3">
            <span className="text-[12.5px] text-ink">{t("common.version")}</span>
            <span className="font-mono text-[11.5px] text-ink-2">
              {info?.version ?? APP_VERSION}
            </span>
          </div>
          <div className="flex items-center justify-between gap-6 border-b border-line py-3">
            <span className="text-[12.5px] text-ink">
              {t("settings.about.platform")}
            </span>
            <span className="font-mono text-[11.5px] text-ink-2">
              {info?.platform ?? "—"}
            </span>
          </div>
          <div className="flex items-center justify-between gap-6 border-b border-line py-3">
            <span className="text-[12.5px] text-ink">Tauri</span>
            <span className="font-mono text-[11.5px] text-ink-2">
              {info?.tauriVersion ?? "—"}
            </span>
          </div>
        </Section>
      </div>
    </div>
  );
}
