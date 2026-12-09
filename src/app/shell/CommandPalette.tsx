import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import {
  ArrowRight,
  Bot,
  FolderOpen,
  MessageSquare,
  Search,
  Settings2,
  Sparkles,
} from "lucide-react";
import { ipc } from "@/ipc/client";
import { useT } from "@/i18n";
import { useUi } from "@/store/ui";
import { cn } from "@/lib/cn";

type Item = {
  id: string;
  group: string;
  label: string;
  hint?: string;
  icon: React.ReactNode;
  run: () => void;
};

export function CommandPalette() {
  const t = useT();
  const open = useUi((s) => s.commandOpen);
  const setOpen = useUi((s) => s.setCommandOpen);
  const chats = useUi((s) => s.chats);
  const models = useUi((s) => s.models);
  const setModels = useUi((s) => s.setModels);
  const providers = useUi((s) => s.providers);
  const openChat = useUi((s) => s.openChat);
  const setSelectedModel = useUi((s) => s.setSelectedModel);
  const setActiveTarget = useUi((s) => s.setActiveTarget);
  const newChat = useUi((s) => s.newChat);
  const setView = useUi((s) => s.setView);
  const chooseWorkspace = useUi((s) => s.chooseWorkspace);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setIndex(0);
    window.setTimeout(() => inputRef.current?.focus(), 20);
    if (useUi.getState().models.length === 0) {
      ipc
        .modelsList()
        .then((list) => setModels(list))
        .catch(() => undefined);
    }
  }, [open, setModels]);

  const items = useMemo<Item[]>(() => {
    const actions: Item[] = [
      {
        id: "action-new-chat",
        group: t("shell.group.actions"),
        label: t("shell.newChat"),
        hint: "Ctrl+N",
        icon: <MessageSquare size={14} />,
        run: newChat,
      },
      {
        id: "action-models",
        group: t("shell.group.actions"),
        label: t("shell.catalog"),
        icon: <Sparkles size={14} />,
        run: () => setView("models"),
      },
      {
        id: "action-settings",
        group: t("shell.group.actions"),
        label: t("shell.nav.settings"),
        icon: <Settings2 size={14} />,
        run: () => setView("settings"),
      },
      {
        id: "action-workspace",
        group: t("shell.group.actions"),
        label: t("shell.chooseWorkspace"),
        icon: <FolderOpen size={14} />,
        run: () => void chooseWorkspace(),
      },
    ];

    const chatItems: Item[] = chats.slice(0, 8).map((chat) => ({
      id: `chat-${chat.id}`,
      group: t("shell.group.chats"),
      label: chat.title,
      hint: t("shell.messageCount", { n: chat.messageCount }),
      icon: <MessageSquare size={14} />,
      run: () => void openChat(chat.id),
    }));

    const localItems: Item[] = models.map((model) => ({
      id: `model-${model.id}`,
      group: t("shell.localModels"),
      label: model.name,
      hint: model.quantization ?? undefined,
      icon: <Bot size={14} />,
      run: () => setSelectedModel(model.id),
    }));

    const providerItems: Item[] = providers.flatMap((provider) =>
      provider.enabledModels.map((modelId) => ({
        id: `provider-${provider.id}-${modelId}`,
        group: t("shell.group.api"),
        label: modelId,
        hint: provider.name,
        icon: <Bot size={14} />,
        run: () =>
          setActiveTarget({
            kind: "provider",
            providerId: provider.id,
            providerName: provider.name,
            preset: provider.preset,
            modelId,
            modelName: modelId,
            supportsVision: provider.supportsVision,
          }),
      })),
    );

    return [...actions, ...chatItems, ...localItems, ...providerItems];
  }, [
    chats,
    models,
    providers,
    newChat,
    openChat,
    setActiveTarget,
    setSelectedModel,
    setView,
    chooseWorkspace,
    t,
  ]);

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return items;
    return items.filter((item) =>
      `${item.label} ${item.hint ?? ""} ${item.group}`
        .toLowerCase()
        .includes(needle),
    );
  }, [items, query]);

  useEffect(() => {
    setIndex(0);
  }, [query]);

  const choose = (item: Item | undefined) => {
    if (!item) return;
    setOpen(false);
    item.run();
  };

  return (
    <AnimatePresence>
      {open ? (
        <motion.div
          className="fixed inset-0 z-50 flex items-start justify-center bg-black/55 px-4 pt-[14vh]"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          onMouseDown={(event) => {
            if (event.target === event.currentTarget) setOpen(false);
          }}
        >
          <motion.div
            role="dialog"
            aria-label={t("shell.commandPalette")}
            data-command-palette
            initial={{ opacity: 0, y: -8, scale: 0.99 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: -6, scale: 0.99 }}
            transition={{ duration: 0.14, ease: [0.22, 1, 0.36, 1] }}
            className="w-[560px] max-w-full overflow-hidden rounded-lg border border-line-strong bg-surface-1 shadow-[0_24px_80px_rgba(0,0,0,0.55)]"
          >
            <div className="flex h-11 items-center gap-2 border-b border-line px-3">
              <Search size={14} className="shrink-0 text-ink-3" />
              <input
                ref={inputRef}
                value={query}
                aria-label={t("shell.searchCommands")}
                placeholder={t("shell.palettePlaceholder")}
                spellCheck={false}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "ArrowDown") {
                    event.preventDefault();
                    setIndex((value) =>
                      filtered.length ? (value + 1) % filtered.length : 0,
                    );
                  } else if (event.key === "ArrowUp") {
                    event.preventDefault();
                    setIndex((value) =>
                      filtered.length
                        ? (value - 1 + filtered.length) % filtered.length
                        : 0,
                    );
                  } else if (event.key === "Enter") {
                    event.preventDefault();
                    choose(filtered[index]);
                  } else if (event.key === "Escape") {
                    event.preventDefault();
                    setOpen(false);
                  }
                }}
                className="h-full min-w-0 flex-1 bg-transparent text-[12.5px] text-ink placeholder:text-ink-3 focus:outline-none"
              />
              <kbd className="rounded border border-line px-1.5 py-0.5 font-mono text-[9.5px] text-ink-3">
                ESC
              </kbd>
            </div>

            <div className="max-h-[46vh] overflow-y-auto py-1" role="listbox">
              {filtered.length ? (
                filtered.map((item, position) => {
                  const first = position === 0 || filtered[position - 1]?.group !== item.group;
                  return (
                    <div key={item.id}>
                      {first ? (
                        <div className="px-3 pb-1 pt-2 text-[9.5px] uppercase tracking-[0.1em] text-ink-3">
                          {item.group}
                        </div>
                      ) : null}
                      <button
                        type="button"
                        role="option"
                        aria-selected={position === index}
                        data-command-item={item.id}
                        onMouseEnter={() => setIndex(position)}
                        onClick={() => choose(item)}
                        className={cn(
                          "flex h-8 w-full items-center gap-2.5 px-3 text-left",
                          position === index ? "bg-surface-3" : "hover:bg-surface-2",
                        )}
                      >
                        <span className="shrink-0 text-ink-3">{item.icon}</span>
                        <span className="min-w-0 flex-1 truncate text-[12px] text-ink">
                          {item.label}
                        </span>
                        {item.hint ? (
                          <span className="shrink-0 truncate font-mono text-[9.5px] text-ink-3">
                            {item.hint}
                          </span>
                        ) : null}
                        {position === index ? (
                          <ArrowRight size={11} className="shrink-0 text-ink-3" />
                        ) : null}
                      </button>
                    </div>
                  );
                })
              ) : (
                <p className="px-3 py-6 text-center text-[11px] text-ink-3">
                  {t("shell.noResults")}
                </p>
              )}
            </div>
          </motion.div>
        </motion.div>
      ) : null}
    </AnimatePresence>
  );
}
