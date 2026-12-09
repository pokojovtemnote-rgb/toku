import { useEffect, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Plus, RefreshCw, Server, Trash2 } from "lucide-react";
import { ipc, toAppError } from "@/ipc/client";
import type { McpSaveRequest, McpServer } from "@/ipc/contracts";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";

type Form = {
  id: string | null;
  name: string;
  enabled: boolean;
  transport: "stdio" | "http";
  command: string;
  args: string;
  url: string;
  token: string;
  allowedTools: string[];
};

const empty: Form = {
  id: null,
  name: "",
  enabled: true,
  transport: "stdio",
  command: "",
  args: "",
  url: "",
  token: "",
  allowedTools: [],
};

function formFor(server?: McpServer): Form {
  if (!server) return { ...empty };
  return {
    id: server.id,
    name: server.name,
    enabled: server.enabled,
    transport: server.transport.type,
    command: server.transport.type === "stdio" ? server.transport.command : "",
    args: server.transport.type === "stdio" ? server.transport.args.join("\n") : "",
    url: server.transport.type === "http" ? server.transport.url : "",
    token: "",
    allowedTools: server.allowedTools,
  };
}

function requestFor(form: Form): McpSaveRequest {
  return {
    id: form.id ?? undefined,
    name: form.name.trim(),
    enabled: form.enabled,
    transport:
      form.transport === "stdio"
        ? {
            type: "stdio",
            command: form.command.trim(),
            args: form.args
              .split(/\r?\n/)
              .map((arg) => arg.trim())
              .filter(Boolean),
            env: {},
          }
        : { type: "http", url: form.url.trim(), headers: {} },
    allowedTools: form.allowedTools,
    token: form.token.trim() || (form.id ? undefined : null),
  };
}

function toolsLabel(count: number): string {
  const mod10 = count % 10;
  const mod100 = count % 100;
  if (mod10 === 1 && mod100 !== 11) return `${count} инструмент`;
  if (mod10 >= 2 && mod10 <= 4 && !(mod100 >= 12 && mod100 <= 14)) {
    return `${count} инструмента`;
  }
  return `${count} инструментов`;
}

function StatusDot({ server }: { server: McpServer }) {
  return (
    <span className="flex shrink-0 items-center gap-1.5 text-[10.5px] text-ink-3">
      <span
        className={cn(
          "h-1.5 w-1.5 rounded-full",
          server.status === "connected"
            ? "bg-[#34D399]"
            : server.status === "error"
              ? "bg-[#F87171]"
              : "bg-ink-3/50",
        )}
      />
      {server.status === "connected"
        ? toolsLabel(server.tools.length)
        : server.status === "error"
          ? "Ошибка"
          : "Выключен"}
    </span>
  );
}

function McpDialog({
  server,
  onClose,
  onSaved,
}: {
  server?: McpServer;
  onClose: () => void;
  onSaved: () => void;
}) {
  const [form, setForm] = useState<Form>(() => formFor(server));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const save = async () => {
    if (!form.name.trim()) {
      setError("Введите название сервера.");
      return;
    }
    if (form.transport === "stdio" && !form.command.trim()) {
      setError("Введите команду запуска MCP-сервера.");
      return;
    }
    if (form.transport === "http" && !form.url.trim()) {
      setError("Введите URL MCP-сервера.");
      return;
    }
    setSaving(true);
    setError(null);
    try {
      await ipc.mcpSave(requestFor(form));
      onSaved();
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setSaving(false);
    }
  };

  return (
    <motion.div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-6"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <motion.div
        role="dialog"
        aria-label="MCP-сервер"
        data-mcp-dialog
        initial={{ opacity: 0, y: 10, scale: 0.985 }}
        animate={{ opacity: 1, y: 0, scale: 1 }}
        exit={{ opacity: 0, y: 6, scale: 0.99 }}
        transition={spring}
        className="w-[520px] max-w-full rounded-lg border border-line bg-surface-1 shadow-2xl"
      >
        <div className="border-b border-line px-4 py-3">
          <div className="text-[13px] font-medium text-ink">
            {server ? "Настроить MCP-сервер" : "Подключить MCP-сервер"}
          </div>
          <p className="mt-1 text-[11px] leading-relaxed text-ink-3">
            Toku запускает только выбранные инструменты и спрашивает разрешение
            перед каждым вызовом.
          </p>
        </div>

        <div className="space-y-3 px-4 py-4">
          <label className="block">
            <span className="text-[11px] text-ink-2">Название</span>
            <input
              value={form.name}
              aria-label="Название MCP-сервера"
              onChange={(event) => setForm({ ...form, name: event.target.value })}
              className="mt-1 h-7 w-full rounded border border-line bg-surface-2 px-2 text-[12px] text-ink focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
            />
          </label>

          <div className="flex items-center gap-2">
            <span className="text-[11px] text-ink-2">Транспорт</span>
            <div className="flex items-center gap-0.5 rounded-md border border-line bg-surface-1 p-0.5">
              {(["stdio", "http"] as const).map((transport) => (
                <button
                  key={transport}
                  type="button"
                  onClick={() => setForm({ ...form, transport })}
                  aria-pressed={form.transport === transport}
                  className={cn(
                    "h-6 rounded px-2 font-mono text-[10.5px] transition-colors",
                    form.transport === transport
                      ? "bg-surface-3 text-ink"
                      : "text-ink-3 hover:text-ink-2",
                  )}
                >
                  {transport === "stdio" ? "stdio" : "HTTP/SSE"}
                </button>
              ))}
            </div>
          </div>

          {form.transport === "stdio" ? (
            <>
              <label className="block">
                <span className="text-[11px] text-ink-2">Команда</span>
                <input
                  value={form.command}
                  aria-label="Команда MCP"
                  spellCheck={false}
                  onChange={(event) => setForm({ ...form, command: event.target.value })}
                  placeholder="npx"
                  className="mt-1 h-7 w-full rounded border border-line bg-surface-2 px-2 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
                />
              </label>
              <label className="block">
                <span className="text-[11px] text-ink-2">
                  Аргументы <span className="text-ink-3">— по одному в строке</span>
                </span>
                <textarea
                  value={form.args}
                  aria-label="Аргументы MCP"
                  spellCheck={false}
                  rows={3}
                  onChange={(event) => setForm({ ...form, args: event.target.value })}
                  placeholder={"-y\n@modelcontextprotocol/server-filesystem\nC:\\Projects"}
                  className="mt-1 w-full resize-y rounded border border-line bg-surface-2 px-2 py-1.5 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
                />
              </label>
            </>
          ) : (
            <>
              <label className="block">
                <span className="text-[11px] text-ink-2">URL</span>
                <input
                  value={form.url}
                  aria-label="URL MCP"
                  spellCheck={false}
                  onChange={(event) => setForm({ ...form, url: event.target.value })}
                  placeholder="https://mcp.example.com/mcp"
                  className="mt-1 h-7 w-full rounded border border-line bg-surface-2 px-2 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
                />
              </label>
              <label className="block">
                <span className="text-[11px] text-ink-2">
                  Bearer-токен <span className="text-ink-3">— необязательно</span>
                </span>
                <input
                  type="password"
                  value={form.token}
                  autoComplete="off"
                  aria-label="Токен MCP"
                  onChange={(event) => setForm({ ...form, token: event.target.value })}
                  placeholder={server ? "Оставьте пустым, чтобы сохранить" : "Токен доступа"}
                  className="mt-1 h-7 w-full rounded border border-line bg-surface-2 px-2 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
                />
              </label>
            </>
          )}

          {server && server.tools.length > 0 ? (
            <div>
              <div className="mb-1.5 flex items-center justify-between">
                <span className="text-[11px] text-ink-2">Разрешённые инструменты</span>
                <span className="text-[10px] text-ink-3">
                  {form.allowedTools.length} из {server.tools.length}
                </span>
              </div>
              <div className="max-h-40 overflow-y-auto rounded border border-line">
                {server.tools.map((tool) => {
                  const checked = form.allowedTools.includes(tool.name);
                  return (
                    <label
                      key={tool.name}
                      className="flex cursor-pointer items-start gap-2 border-b border-line px-2.5 py-1.5 last:border-b-0 hover:bg-surface-2"
                    >
                      <input
                        type="checkbox"
                        checked={checked}
                        aria-label={`Разрешить ${tool.name}`}
                        onChange={() =>
                          setForm({
                            ...form,
                            allowedTools: checked
                              ? form.allowedTools.filter((name) => name !== tool.name)
                              : [...form.allowedTools, tool.name],
                          })
                        }
                        className="mt-0.5 h-3 w-3 accent-[var(--accent)]"
                      />
                      <span className="min-w-0">
                        <span className="block font-mono text-[10.5px] text-ink">
                          {tool.name}
                        </span>
                        {tool.description ? (
                          <span className="mt-0.5 block text-[10px] leading-snug text-ink-3">
                            {tool.description}
                          </span>
                        ) : null}
                      </span>
                    </label>
                  );
                })}
              </div>
              <p className="mt-1 text-[10px] leading-snug text-ink-3">
                Инструменты без галочки не видны модели. Каждый вызов всё равно
                требует отдельного подтверждения.
              </p>
            </div>
          ) : server ? (
            <p className="rounded border border-line bg-surface-2 px-2.5 py-2 text-[10.5px] leading-relaxed text-ink-3">
              Список инструментов появится после успешного подключения. Сохраните
              сервер и нажмите «Обновить» в списке.
            </p>
          ) : null}

          <label className="flex cursor-pointer items-center gap-2 text-[11.5px] text-ink-2">
            <input
              type="checkbox"
              checked={form.enabled}
              aria-label="Включить MCP-сервер"
              onChange={(event) => setForm({ ...form, enabled: event.target.checked })}
              className="h-3 w-3 accent-[var(--accent)]"
            />
            Подключён
          </label>

          {error ? <p className="text-[11px] text-[#F87171]">{error}</p> : null}
        </div>

        <div className="flex items-center justify-end gap-1.5 border-t border-line px-4 py-2.5">
          <button
            type="button"
            onClick={onClose}
            className="h-7 rounded px-2.5 text-[11px] text-ink-3 hover:text-ink"
          >
            Отмена
          </button>
          <button
            type="button"
            onClick={() => void save()}
            disabled={saving}
            className="h-7 rounded bg-accent px-3 text-[11px] text-white transition-colors hover:bg-accent-hover disabled:opacity-60"
          >
            {saving ? "Сохраняю…" : "Сохранить"}
          </button>
        </div>
      </motion.div>
    </motion.div>
  );
}

export function McpSettings() {
  const [servers, setServers] = useState<McpServer[]>([]);
  const [editing, setEditing] = useState<McpServer | null | undefined>(undefined);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const refresh = async () => {
    setLoading(true);
    try {
      setServers(await ipc.mcpList());
      setError(null);
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void refresh();
  }, []);

  const remove = async (server: McpServer) => {
    if (!window.confirm(`Отключить MCP-сервер «${server.name}»?`)) return;
    try {
      await ipc.mcpDelete(server.id);
      await refresh();
    } catch (cause) {
      setError(toAppError(cause).message);
    }
  };

  return (
    <div data-mcp-settings>
      <div className="flex items-center justify-between gap-4 border-b border-line py-3">
        <div className="min-w-0">
          <div className="text-[12.5px] text-ink">MCP-серверы</div>
          <div className="mt-0.5 text-[11.5px] leading-relaxed text-ink-3">
            Локальные stdio и удалённые Streamable HTTP/SSE серверы. Только
            отмеченные инструменты попадают в модель.
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          <button
            type="button"
            onClick={() => void refresh()}
            disabled={loading}
            aria-label="Обновить MCP-серверы"
            className="flex h-7 items-center gap-1.5 rounded border border-line px-2 text-[11px] text-ink-2 transition-colors hover:bg-surface-3 hover:text-ink disabled:opacity-60"
          >
            <RefreshCw size={11} className={cn(loading && "animate-spin")} />
            Обновить
          </button>
          <button
            type="button"
            onClick={() => setEditing(null)}
            className="flex h-7 items-center gap-1.5 rounded bg-accent px-2.5 text-[11px] text-white transition-colors hover:bg-accent-hover"
          >
            <Plus size={12} />
            Добавить
          </button>
        </div>
      </div>

      {servers.length > 0 ? (
        <div className="mt-3 rounded-md border border-line">
          {servers.map((server) => (
            <div
              key={server.id}
              data-mcp-server={server.id}
              className="flex items-center gap-2.5 border-b border-line px-3 py-2 last:border-b-0"
            >
              <Server size={14} className="shrink-0 text-ink-3" />
              <button
                type="button"
                onClick={() => setEditing(server)}
                className="min-w-0 flex-1 text-left"
              >
                <span className="block truncate text-[12px] text-ink">
                  {server.name}
                </span>
                <span className="block truncate font-mono text-[9.5px] text-ink-3">
                  {server.transport.type === "stdio"
                    ? `${server.transport.command} ${server.transport.args.join(" ")}`
                    : server.transport.url}
                </span>
              </button>
              <StatusDot server={server} />
              <button
                type="button"
                aria-label={`Удалить ${server.name}`}
                onClick={() => void remove(server)}
                className="flex h-6 w-6 items-center justify-center rounded text-ink-3 transition-colors hover:bg-surface-3 hover:text-[#F87171]"
              >
                <Trash2 size={12} />
              </button>
            </div>
          ))}
        </div>
      ) : (
        <p className="mt-3 rounded-md border border-dashed border-line px-3 py-4 text-center text-[11px] text-ink-3">
          {loading ? "Проверяю подключения…" : "MCP-серверы пока не подключены."}
        </p>
      )}

      {error ? <p className="mt-2 text-[11px] text-[#F87171]">{error}</p> : null}

      <p className="mt-2 text-[10.5px] leading-relaxed text-ink-3">
        Команда stdio-сервера запускается без окна консоли и в отдельном
        Job Object: при остановке Toku дочерние процессы завершаются. Токены
        хранятся в системном хранилище ОС, не в SQLite.
      </p>

      <AnimatePresence>
        {editing !== undefined ? (
          <McpDialog
            server={editing ?? undefined}
            onClose={() => setEditing(undefined)}
            onSaved={() => {
              setEditing(undefined);
              void refresh();
            }}
          />
        ) : null}
      </AnimatePresence>
    </div>
  );
}
