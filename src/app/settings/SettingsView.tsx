import { useEffect, useState } from "react";
import { motion } from "framer-motion";
import { Select } from "@/components/Select";
import { EnginePanel } from "@/features/engine/EnginePanel";
import { HardwarePanel } from "@/features/hardware/HardwarePanel";
import { McpSettings } from "@/features/mcp/McpSettings";
import { ProviderCatalog } from "@/features/providers/ProviderCatalog";
import { ipc, toAppError } from "@/ipc/client";
import type { AppInfo, Settings, UiScale } from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";
import { useUi } from "@/store/ui";

const CONTEXT_OPTIONS: Array<number | null> = [null, 4096, 8192, 16384, 32768, 65536];

const BACKENDS = [
  { value: "", label: "Авто" },
  { value: "cuda", label: "CUDA" },
  { value: "vulkan", label: "Vulkan" },
  { value: "metal", label: "Metal" },
  { value: "cpu", label: "CPU" },
];

const SEARCH_PROVIDERS = [
  { value: "duckduckgo", label: "DuckDuckGo" },
  { value: "searxng", label: "SearXNG (свой инстанс)" },
];

const UI_SCALES: Array<{ value: UiScale; label: string }> = [
  { value: "compact", label: "Компактный (92%)" },
  { value: "normal", label: "Обычный (100%)" },
  { value: "large", label: "Крупный (112%)" },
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
      setTokenError("Введите токен Hugging Face.");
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

  return (
    <div className="h-full overflow-y-auto">
      <div className="max-w-[840px] px-6 py-6">
        <h1 className="text-[15px] font-medium tracking-[-0.01em] text-ink">
          Настройки
        </h1>

        <Section title="Модель">
          <Row
            title="Окно контекста"
            description="В режиме Авто подбирается безопасно под свободную память и модель."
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
                      {value === null ? "Авто" : `${value / 1024}K`}
                    </span>
                  </button>
                );
              })}
            </div>
          </Row>

          <Row
            title="Бэкенд"
            description="Авто выбирает ускорение при первом запуске движка."
          >
            <Select
              value={settings.preferredBackend ?? ""}
              options={BACKENDS}
              onChange={(value) => save({ preferredBackend: value || null })}
              label="Бэкенд"
              className="w-[132px]"
            />
          </Row>
        </Section>

        <Section title="Поиск">
          <Row
            title="Провайдер"
            description="Используется инструментом Web в чате."
          >
            <Select
              value={settings.webProvider ?? "duckduckgo"}
              options={SEARCH_PROVIDERS}
              onChange={(value) => save({ webProvider: value })}
              label="Провайдер поиска"
              className="w-[178px]"
            />
          </Row>
          {settings.webProvider === "searxng" ? (
            <div className="border-b border-line py-3">
              <div className="text-[12.5px] text-ink">URL SearXNG</div>
              <div className="mt-0.5 text-[11.5px] leading-relaxed text-ink-3">
                Публичный инстанс с JSON API. Локальные и приватные адреса
                блокируются защитой от SSRF.
              </div>
              <div className="mt-2 flex items-center gap-1.5">
                <input
                  value={searxngUrl}
                  spellCheck={false}
                  placeholder="https://searx.example.com"
                  aria-label="URL SearXNG"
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
                  {searchSaved ? "Сохранено" : "Сохранить"}
                </button>
              </div>
              {searchError ? (
                <p className="mt-1.5 text-[11px] text-[#F87171]">{searchError}</p>
              ) : null}
            </div>
          ) : null}
        </Section>

        <Section title="API и провайдеры">
          <ProviderCatalog />
        </Section>

        <Section title="MCP">
          <McpSettings />
        </Section>

        <Section title="Hugging Face">
          <div className="border-b border-line py-3">
            <div className="flex items-center justify-between gap-6">
              <div className="min-w-0">
                <div className="text-[12.5px] text-ink">Токен</div>
                <div className="mt-0.5 text-[11.5px] leading-relaxed text-ink-3">
                  Для gated-репозиториев. Хранится в системном хранилище ОС
                  (Windows Credential Manager / macOS Keychain / Linux Secret
                  Service), не в SQLite.
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <input
                  type="password"
                  value={token}
                  autoComplete="off"
                  spellCheck={false}
                  placeholder={tokenSaved ? "Токен сохранён" : "hf_…"}
                  aria-label="Токен Hugging Face"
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
                  Сохранить
                </button>
                {tokenSaved ? (
                  <button
                    type="button"
                    onClick={() => void removeToken()}
                    className="h-7 rounded px-2 text-[11px] text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink"
                  >
                    Удалить
                  </button>
                ) : null}
              </div>
            </div>
            {tokenError ? (
              <p className="mt-1.5 text-[11px] text-[#F87171]">{tokenError}</p>
            ) : null}
          </div>
        </Section>

        <Section title="Интерфейс">
          <Row
            title="Масштаб интерфейса"
            description="Размер всего интерфейса на FullHD и 2K экранах."
          >
            <div className="flex items-center gap-0.5 rounded-md border border-line bg-surface-1 p-0.5">
              {UI_SCALES.map((option) => {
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

        <Section title="Знакомство">
          <Row
            title="Приветствие при запуске"
            description="Скан железа, выбор компаньона и первые шаги."
          >
            <button
              type="button"
              onClick={() => save({ onboardingCompleted: false })}
              className="h-7 rounded border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink"
            >
              Показать
            </button>
          </Row>
        </Section>

        <Section title="Компьютер">
          <HardwarePanel report={hardware} />
        </Section>

        <Section title="Движок">
          <EnginePanel />
        </Section>

        <Section title="О приложении">
          <div className="flex items-center justify-between gap-6 border-b border-line py-3">
            <span className="text-[12.5px] text-ink">Версия</span>
            <span className="font-mono text-[11.5px] text-ink-2">
              {info?.version ?? "0.1.0"}
            </span>
          </div>
          <div className="flex items-center justify-between gap-6 border-b border-line py-3">
            <span className="text-[12.5px] text-ink">Платформа</span>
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
