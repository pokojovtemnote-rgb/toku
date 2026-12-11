import { useUpdates } from "@/store/updates";
import { ScanModels } from "@/app/models/ScanModels";
import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "framer-motion";
import { ExternalLink, FolderOpen, X } from "lucide-react";
import { useConfirm } from "@/components/ConfirmProvider";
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
import { useUi } from "@/store/ui";
import type { ToolId } from "@/store/ui";
import {
  Segmented,
  SettingNote,
  SettingRow,
  SettingsCard,
  SettingsSwitch,
  SettingValueRow,
} from "./SettingsCard";
import { SettingsNav } from "./SettingsNav";
import { DesktopSettings } from "./DesktopSettings";
import type { SettingsSection } from "./SettingsNav";
import { SkillsSettings } from "./SkillsSettings";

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

const SECTION_TITLE: Record<SettingsSection, TKey> = {
  general: "settings.nav.general",
  engine: "settings.nav.engine",
  providers: "settings.nav.providers",
  agent: "settings.nav.agent",
  search: "settings.nav.search",
  mcp: "settings.nav.mcp",
  skills: "settings.nav.skills",
  about: "settings.nav.about",
};

const TOOL_ROWS: Array<{ id: ToolId; titleKey: TKey; descriptionKey: TKey }> = [
  {
    id: "files",
    titleKey: "settings.agent.tool.files",
    descriptionKey: "settings.agent.tool.filesDesc",
  },
  {
    id: "terminal",
    titleKey: "settings.agent.tool.terminal",
    descriptionKey: "settings.agent.tool.terminalDesc",
  },
  {
    id: "web",
    titleKey: "settings.agent.tool.web",
    descriptionKey: "settings.agent.tool.webDesc",
  },
  {
    id: "mcp",
    titleKey: "settings.agent.tool.mcp",
    descriptionKey: "settings.agent.tool.mcpDesc",
  },
];

const PANEL_EASE: [number, number, number, number] = [0.22, 1, 0.36, 1];

const ACTION_BUTTON =
  "h-7 rounded-md border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:border-line-strong hover:bg-surface-3 hover:text-ink disabled:cursor-default disabled:opacity-50";

const INPUT_CLASS =
  "h-7 rounded-md border border-line bg-surface-2 px-2 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35";

export function SettingsView() {
  const settings = useUi((s) => s.settings);
  const setSettings = useUi((s) => s.setSettings);
  const hardware = useUi((s) => s.hardware);
  const updates = useUpdates();
  const workspaceRoot = useUi((s) => s.workspaceRoot);
  const workspaceBusy = useUi((s) => s.workspaceBusy);
  const chooseWorkspace = useUi((s) => s.chooseWorkspace);
  const tools = useUi((s) => s.tools);
  const toggleTool = useUi((s) => s.toggleTool);
  const language = useUi((s) => s.settings.language) ?? detectLocale();
  const t = useT();
  const confirm = useConfirm();
  const reducedMotion = useReducedMotion() ?? false;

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
  const contextOptions = CONTEXT_OPTIONS.map((value) => ({
    value: value === null ? "auto" : String(value),
    label: value === null ? t("common.auto") : `${value / 1024}K`,
    mono: true,
  }));

  const [section, setSection] = useState<SettingsSection>("general");
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [token, setToken] = useState("");
  const [tokenSaved, setTokenSaved] = useState(false);
  const [tokenError, setTokenError] = useState<string | null>(null);
  const [searxngUrl, setSearxngUrl] = useState("");
  const [searchSaved, setSearchSaved] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
  }, [section]);

  useEffect(() => {
    const target = window as Window & { __tokuOpenSkills?: boolean };
    const openSkills = () => {
      target.__tokuOpenSkills = false;
      setSection("skills");
    };
    window.addEventListener("toku:open-skills", openSkills);
    if (target.__tokuOpenSkills) openSkills();
    return () => {
      window.removeEventListener("toku:open-skills", openSkills);
    };
  }, []);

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

  const clearWorkspace = async () => {
    const confirmed = await confirm({
      title: t("settings.agent.workspace"),
      description: t("settings.agent.folderDesc"),
      confirmLabel: t("settings.agent.clear"),
      destructive: true,
    });
    if (confirmed) await chooseWorkspace(true);
  };

  const resetOnboarding = async () => {
    const confirmed = await confirm({
      title: t("settings.onboarding.title"),
      description: t("settings.onboarding.desc"),
      confirmLabel: t("settings.onboarding.showAgain"),
    });
    if (confirmed) save({ onboardingCompleted: false });
  };

  const removeToken = async () => {
    const confirmed = await confirm({
      title: t("common.confirmTitle"),
      description: t("common.cannotUndo"),
      confirmLabel: t("common.delete"),
      destructive: true,
    });
    if (!confirmed) return;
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

  const buildLabel = import.meta.env.PROD
    ? t("settings.about.buildRelease")
    : t("settings.about.buildDev");

  const panelTransition = reducedMotion
    ? { duration: 0.12 }
    : { duration: 0.22, ease: PANEL_EASE };

  return (
    <div className="flex h-full min-h-0 bg-canvas">
      <SettingsNav value={section} onChange={setSection} />

      <div ref={scrollRef} className="min-h-0 flex-1 overflow-y-auto">
        <AnimatePresence mode="wait" initial={false}>
          <motion.div
            key={section}
            initial={reducedMotion ? { opacity: 0 } : { opacity: 0, x: 10 }}
            animate={{ opacity: 1, x: 0 }}
            exit={reducedMotion ? { opacity: 0 } : { opacity: 0, x: -6 }}
            transition={panelTransition}
            className="mx-auto w-full max-w-[760px] px-7 py-7"
          >
            <h1 className="text-[15px] font-medium tracking-[-0.01em] text-ink">
              {t(SECTION_TITLE[section])}
            </h1>

            <div className="mt-5 space-y-5">
              {section === "general" ? (
                <>
                  <SettingsCard label={t("settings.section.interface")}>
                    <SettingRow
                      title={t("settings.language.title")}
                      description={t("settings.language.desc")}
                    >
                      <Segmented
                        value={language}
                        label={t("settings.language.title")}
                        layoutId="settings-language"
                        onChange={(value) =>
                          save({ language: value === "ru" ? "ru" : "en" })
                        }
                        options={[
                          {
                            value: "en",
                            label: t("settings.language.english"),
                          },
                          {
                            value: "ru",
                            label: t("settings.language.russian"),
                          },
                        ]}
                      />
                    </SettingRow>
                    <SettingRow
                      title={t("settings.uiScale.title")}
                      description={t("settings.uiScale.desc")}
                    >
                      <Segmented
                        value={settings.uiScale ?? "normal"}
                        label={t("settings.uiScale.title")}
                        layoutId="settings-scale"
                        onChange={(value) =>
                          save({ uiScale: value as UiScale })
                        }
                        options={scaleOptions}
                      />
                    </SettingRow>
                  </SettingsCard>

                  <DesktopSettings />

                  <SettingsCard label={t("settings.section.onboarding")}>
                    <SettingRow
                      title={t("settings.onboarding.title")}
                      description={t("settings.onboarding.desc")}
                    >
                      <button
                        type="button"
                        onClick={() => void resetOnboarding()}
                        className={ACTION_BUTTON}
                      >
                        {t("settings.onboarding.showAgain")}
                      </button>
                    </SettingRow>
                  </SettingsCard>

                  <SettingsCard label={t("settings.section.hf")}>
                    <div className="py-3">
                      <div className="flex flex-wrap items-start justify-between gap-4">
                        <div className="min-w-0 flex-1">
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
                                : t("settings.hf.placeholder")
                            }
                            aria-label={t("settings.hf.aria")}
                            onChange={(event) => setToken(event.target.value)}
                            onKeyDown={(event) => {
                              if (event.key === "Enter") {
                                void saveToken();
                              }
                            }}
                            className={cn(INPUT_CLASS, "w-[176px]")}
                          />
                          <button
                            type="button"
                            onClick={() => void saveToken()}
                            className={ACTION_BUTTON}
                          >
                            {t("common.save")}
                          </button>
                          {tokenSaved ? (
                            <button
                              type="button"
                              onClick={() => void removeToken()}
                              className={cn(ACTION_BUTTON, "border-transparent")}
                            >
                              {t("common.delete")}
                            </button>
                          ) : null}
                        </div>
                      </div>
                      <div className="mt-2 flex items-center gap-1.5 text-[11px] text-ink-3">
                        <span
                          className={cn(
                            "h-[5px] w-[5px] rounded-full",
                            tokenSaved ? "bg-accent" : "bg-ink-3",
                          )}
                        />
                        {tokenSaved
                          ? t("settings.hf.savedPlaceholder")
                          : t("settings.hf.notSaved")}
                      </div>
                      {tokenError ? (
                        <p className="mt-1.5 text-[11px] text-[#F87171]">
                          {tokenError}
                        </p>
                      ) : null}
                    </div>
                  </SettingsCard>
                </>
              ) : null}

              {section === "engine" ? (
                <>
                  <ScanModels />
                  <SettingsCard label={t("settings.section.hardware")}>
                    <HardwarePanel report={hardware} />
                  </SettingsCard>

                  <SettingsCard label={t("settings.section.engine")}>
                    <EnginePanel />
                  </SettingsCard>

                  <SettingsCard label={t("settings.section.model")}>
                    <SettingRow
                      title={t("settings.ctx.title")}
                      description={t("settings.ctx.desc")}
                    >
                      <Segmented
                        value={
                          settings.ctxLimit === null
                            ? "auto"
                            : String(settings.ctxLimit)
                        }
                        label={t("settings.ctx.title")}
                        layoutId="settings-context"
                        onChange={(value) =>
                          save({
                            ctxLimit:
                              value === "auto" ? null : Number(value),
                          })
                        }
                        options={contextOptions}
                      />
                    </SettingRow>
                    <SettingRow
                      title={t("settings.backend.title")}
                      description={t("settings.backend.desc")}
                    >
                      <Select
                        value={settings.preferredBackend ?? ""}
                        options={backendOptions}
                        onChange={(value) =>
                          save({ preferredBackend: value || null })
                        }
                        label={t("settings.backend.title")}
                        className="w-[132px]"
                      />
                    </SettingRow>
                  </SettingsCard>
                </>
              ) : null}

              {section === "providers" ? (
                <SettingsCard label={t("settings.section.providers")}>
                  <div className="border-b border-line py-3">
                    <ProviderCatalog />
                  </div>
                  <SettingNote
                    description={t("settings.providers.keyringNote")}
                  />
                </SettingsCard>
              ) : null}

              {section === "agent" ? (
                <>
                  <SettingsCard label={t("settings.agent.workspace")}>
                    <div className="flex flex-wrap items-start justify-between gap-4 border-b border-line py-3.5 last:border-b-0">
                      <div className="min-w-0 flex-1">
                        <div className="text-[12.5px] text-ink">
                          {t("settings.agent.folder")}
                        </div>
                        <div
                          title={workspaceRoot ?? undefined}
                          className="mt-1 truncate rounded-md border border-line bg-surface-2 px-2 py-1 font-mono text-[11px] text-ink-2"
                        >
                          {workspaceRoot ?? t("settings.agent.folderEmpty")}
                        </div>
                        <div className="mt-1.5 text-[11.5px] leading-relaxed text-ink-3">
                          {t("settings.agent.folderDesc")}
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        <button
                          type="button"
                          disabled={workspaceBusy}
                          onClick={() => void chooseWorkspace(false)}
                          className={cn(
                            ACTION_BUTTON,
                            "inline-flex items-center gap-1.5",
                          )}
                        >
                          <FolderOpen size={11} strokeWidth={1.8} />
                          {t("settings.agent.choose")}
                        </button>
                        <button
                          type="button"
                          disabled={workspaceBusy || !workspaceRoot}
                          onClick={() => void clearWorkspace()}
                          className={cn(
                            ACTION_BUTTON,
                            "inline-flex items-center gap-1.5",
                          )}
                        >
                          <X size={11} strokeWidth={1.8} />
                          {t("settings.agent.clear")}
                        </button>
                      </div>
                    </div>
                  </SettingsCard>

                  <SettingsCard label={t("settings.agent.tools")}>
                    {TOOL_ROWS.map((tool) => (
                      <SettingRow
                        key={tool.id}
                        title={t(tool.titleKey)}
                        description={t(tool.descriptionKey)}
                      >
                        <SettingsSwitch
                          checked={tools[tool.id]}
                          onChange={() => void toggleTool(tool.id)}
                          label={t(tool.titleKey)}
                        />
                      </SettingRow>
                    ))}
                  </SettingsCard>

                  <SettingsCard label={t("settings.agent.safety")}>
                    <SettingNote
                      title={t("settings.agent.diffTitle")}
                      description={t("settings.agent.diffDesc")}
                    />
                    <SettingNote
                      title={t("settings.agent.approvalTitle")}
                      description={t("settings.agent.approvalDesc")}
                    />
                  </SettingsCard>
                </>
              ) : null}

              {section === "search" ? (
                <SettingsCard label={t("settings.section.search")}>
                  <SettingRow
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
                  </SettingRow>

                  <SettingRow
                    title={t("settings.images.title")}
                    description={t("settings.images.desc")}
                  >
                    <SettingsSwitch
                      checked={settings.webImages ?? true}
                      onChange={(value) => save({ webImages: value })}
                      label={t("settings.images.title")}
                    />
                  </SettingRow>

                  {webProvider === "searxng" ? (
                    <div className="border-b border-line py-3 last:border-b-0">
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
                          className={cn(INPUT_CLASS, "min-w-0 flex-1")}
                        />
                        <button
                          type="button"
                          onClick={() => void saveSearch()}
                          className={ACTION_BUTTON}
                        >
                          {searchSaved ? t("common.saved") : t("common.save")}
                        </button>
                      </div>
                      {searchError ? (
                        <p className="mt-1.5 text-[11px] text-[#F87171]">
                          {searchError}
                        </p>
                      ) : null}
                    </div>
                  ) : null}
                </SettingsCard>
              ) : null}

              {section === "mcp" ? (
                <SettingsCard>
                  <div className="py-1 pb-3">
                    <McpSettings />
                  </div>
                </SettingsCard>
              ) : null}

              {section === "skills" ? <SkillsSettings /> : null}

              {section === "about" ? (
                <SettingsCard>
                  <SettingRow title={t("settings.update.auto")}><SettingsSwitch label={t("settings.update.auto")} checked={settings.autoUpdateCheck} onChange={(value) => save({ autoUpdateCheck: value })} /></SettingRow>
                  <SettingRow title={updates.failed ? t("settings.update.offline") : updates.result?.available ? t("settings.update.available", { version: updates.result.version }) : updates.result ? t("settings.update.current") : t("common.loading")}>
                    <button type="button" disabled={updates.busy} onClick={() => void updates.check(true)} className={ACTION_BUTTON}>{t("settings.update.check")}</button>
                    {updates.result?.available ? <a href={updates.result.url} target="_blank" rel="noreferrer" className={ACTION_BUTTON}>{t("settings.update.open")}</a> : null}
                  </SettingRow>
                  <SettingValueRow
                    label={t("common.version")}
                    value={info?.version ?? APP_VERSION}
                  />
                  <SettingValueRow
                    label={t("settings.about.platform")}
                    value={info?.platform ?? "—"}
                  />
                  <SettingValueRow
                    label={t("settings.about.tauri")}
                    value={info?.tauriVersion ?? "—"}
                  />
                  <SettingValueRow
                    label={t("settings.about.buildInfo")}
                    value={buildLabel}
                  />
                  <SettingRow
                    title={t("settings.about.releases")}
                    description={t("settings.about.releasesDesc")}
                  >
                    <a
                      href="https://github.com/pokojovtemnote-rgb/toku/releases"
                      target="_blank"
                      rel="noreferrer"
                      className={cn(
                        ACTION_BUTTON,
                        "inline-flex items-center gap-1.5",
                      )}
                    >
                      {t("settings.about.releasesAction")}
                      <ExternalLink size={11} strokeWidth={1.8} />
                    </a>
                  </SettingRow>
                </SettingsCard>
              ) : null}
            </div>
          </motion.div>
        </AnimatePresence>
      </div>
    </div>
  );
}
