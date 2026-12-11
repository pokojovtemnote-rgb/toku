import { useUpdates } from "@/store/updates";
import { useState } from "react";
import { motion } from "framer-motion";
import {
  Box,
  FolderClosed,
  MessageSquare,
  PanelLeftClose,
  Plus,
  Search,
  Settings,
  Trash2,
} from "lucide-react";
import { useConfirm } from "@/components/ConfirmProvider";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import { spring } from "@/lib/motion";
import { modKey } from "@/lib/platform";
import { useUi, type ViewId } from "@/store/ui";

type NavIcon = React.ComponentType<{
  size?: number;
  strokeWidth?: number;
  className?: string;
}>;

const NAV: Array<{
  id: ViewId;
  labelKey: "shell.nav.chat" | "shell.nav.models";
  icon: NavIcon;
}> = [
  { id: "chat", labelKey: "shell.nav.chat", icon: MessageSquare },
  { id: "models", labelKey: "shell.nav.models", icon: Box },
];

function NavItem({
  id,
  label,
  icon: Icon,
  view,
  onSelect,
}: {
  id: ViewId;
  label: string;
  icon: NavIcon;
  view: ViewId;
  onSelect: (id: ViewId) => void;
}) {
  const active = view === id;
  return (
    <button
      type="button"
      onClick={() => onSelect(id)}
      aria-current={active ? "page" : undefined}
      className={cn(
        "relative flex h-7 w-full items-center gap-2 rounded px-2 text-left text-[13px] transition-colors",
        active ? "text-ink" : "text-ink-2 hover:bg-surface-2 hover:text-ink",
      )}
    >
      {active ? (
        <motion.span
          layoutId="sidebar-nav"
          transition={spring}
          className="absolute inset-0 rounded bg-surface-3"
        />
      ) : null}
      <Icon
        size={14}
        strokeWidth={1.7}
        className={cn("relative shrink-0", active ? "text-ink-2" : "text-ink-3")}
      />
      <span className="relative truncate">{label}</span>
    </button>
  );
}

export function Sidebar() {
  const t = useT();
  const updateAvailable = useUpdates((state) => state.result?.available);
  const confirm = useConfirm();
  const [query, setQuery] = useState("");
  const [renaming, setRenaming] = useState<string | null>(null);
  const [renameTitle, setRenameTitle] = useState("");
  const view = useUi((s) => s.view);
  const workspaceRoot = useUi((s) => s.workspaceRoot);
  const workspaceBusy = useUi((s) => s.workspaceBusy || Boolean(s.streaming));
  const chooseWorkspace = useUi((s) => s.chooseWorkspace);
  const workspaceName =
    workspaceRoot?.split(/[\\/]/).filter(Boolean).at(-1) ?? t("shell.noWorkspace");
  const sidebarOpen = useUi((s) => s.sidebarOpen);
  const chats = useUi((s) => s.chats);
  const activeChatId = useUi((s) => s.activeChatId);
  const setView = useUi((s) => s.setView);
  const toggleSidebar = useUi((s) => s.toggleSidebar);
  const newChat = useUi((s) => s.newChat);
  const openChat = useUi((s) => s.openChat);
  const deleteChat = useUi((s) => s.deleteChat);
  const renameChat = useUi((s) => s.renameChat);
  const visibleChats = chats.filter((chat) =>
    chat.title.toLowerCase().includes(query.trim().toLowerCase()),
  );

  const commitRename = (id: string) => {
    const title = renameTitle.trim();
    if (title) void renameChat(id, title);
    setRenaming(null);
  };

  const removeChat = async (id: string) => {
    const chat = chats.find((item) => item.id === id);
    const confirmed = await confirm({
      title: chat
        ? t("shell.deleteChatName", { title: chat.title })
        : t("shell.deleteChat"),
      description: t("common.cannotUndo"),
      confirmLabel: t("common.delete"),
      destructive: true,
    });
    if (!confirmed) return;
    await deleteChat(id);
  };

  return (
    <motion.aside
      initial={false}
      animate={{ width: sidebarOpen ? 240 : 0 }}
      transition={spring}
      aria-hidden={!sidebarOpen}
      className="shrink-0 overflow-hidden border-r border-line bg-surface-1"
    >
      <div className="flex h-full w-[240px] flex-col">
        <div className="flex h-11 shrink-0 items-center gap-2 border-b border-line px-2.5">
          <img
          src="/favicon.png"
          alt=""
          width={14}
          height={14}
          draggable={false}
          className="shrink-0 rounded-[2px]"
        />
          <span className="truncate text-[12.5px] font-medium tracking-[-0.01em] text-ink">
            Toku
          </span>
          <div className="ml-auto flex items-center">
            <button
              type="button"
              onClick={newChat}
              aria-label={t("shell.newChatShortcut", { key: modKey })}
              title={t("shell.newChatHint", { key: modKey })}
              className="grid h-6 w-6 place-items-center rounded text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink-2"
            >
              <Plus size={14} strokeWidth={1.8} />
            </button>
            <button
              type="button"
              onClick={toggleSidebar}
              aria-label={t("shell.collapseSidebar")}
              title={t("shell.collapseSidebar")}
              className="grid h-6 w-6 place-items-center rounded text-ink-3 transition-colors hover:bg-surface-3 hover:text-ink-2"
            >
              <PanelLeftClose size={14} strokeWidth={1.8} />
            </button>
          </div>
        </div>

        <nav className="shrink-0 space-y-px px-2 pt-2">
          {NAV.map((item) => (
            <NavItem
              key={item.id}
              id={item.id}
              label={t(item.labelKey)}
              icon={item.icon}
              view={view}
              onSelect={setView}
            />
          ))}
        </nav>

        <div className="shrink-0 px-2 pt-2">
          <label className="flex h-7 items-center gap-1.5 rounded border border-transparent bg-surface-2 px-2 text-ink-3 transition-colors focus-within:border-line-strong">
            <Search size={13} strokeWidth={1.7} className="shrink-0" />
            <input
              id="chat-search"
              type="search"
              placeholder={t("shell.searchChats")}
              aria-label={t("shell.searchChats")}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              className="min-w-0 flex-1 bg-transparent text-[12px] text-ink placeholder:text-ink-3 focus:outline-none"
            />
            <kbd className="shrink-0 font-mono text-[10px] text-ink-3">
              {modKey} K
            </kbd>
          </label>
        </div>

        <div className="mt-4 flex shrink-0 items-center justify-between px-3 text-[11px] text-ink-3">
          <span>{t("shell.history")}</span>
          {chats.length > 0 ? (
            <span className="font-mono text-[10.5px]">{chats.length}</span>
          ) : null}
        </div>

        <div className="mt-1 min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {chats.length === 0 ? (
            <p className="px-2 py-1.5 text-[12px] text-ink-3">{t("shell.noChats")}</p>
          ) : visibleChats.length === 0 ? (
            <p className="px-2 py-1.5 text-[12px] text-ink-3">{t("shell.noResults")}</p>
          ) : (
            visibleChats.map((chat) => {
              const active = chat.id === activeChatId && view === "chat";
              return (
                <div
                  key={chat.id}
                  data-chat-row
                  className={cn(
                    "group flex h-7 items-center rounded",
                    active ? "bg-surface-3" : "hover:bg-surface-2",
                  )}
                >
                  {renaming === chat.id ? (
                    <input
                      autoFocus
                      value={renameTitle}
                      onChange={(event) => setRenameTitle(event.target.value)}
                      onBlur={() => commitRename(chat.id)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          commitRename(chat.id);
                        }
                        if (event.key === "Escape") {
                          event.preventDefault();
                          setRenaming(null);
                        }
                      }}
                      aria-label={t("shell.chatTitle")}
                      className="mx-1 h-6 min-w-0 flex-1 rounded border border-line-strong bg-surface-2 px-1.5 text-[12px] text-ink outline-none"
                    />
                  ) : (
                    <button
                      type="button"
                      onClick={() => openChat(chat.id)}
                      onDoubleClick={() => {
                        setRenaming(chat.id);
                        setRenameTitle(chat.title);
                      }}
                      title={t("shell.renameHint")}
                      className={cn(
                        "min-w-0 flex-1 truncate rounded px-2 text-left text-[12px]",
                        active ? "text-ink" : "text-ink-2",
                      )}
                    >
                      {chat.title}
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => void removeChat(chat.id)}
                    aria-label={t("shell.deleteChatName", { title: chat.title })}
                    title={t("shell.deleteChat")}
                    className="mr-1 grid h-5 w-5 shrink-0 place-items-center rounded text-ink-3 opacity-0 transition-opacity hover:bg-surface-3 hover:text-ink focus-visible:opacity-100 group-hover:opacity-100"
                  >
                    <Trash2 size={12} strokeWidth={1.7} />
                  </button>
                </div>
              );
            })
          )}
        </div>

        <div className="shrink-0 border-t border-line p-2">
          <div className="flex items-center gap-1">
            <button
              type="button"
              data-workspace-trigger
              disabled={workspaceBusy}
              onClick={() => void chooseWorkspace()}
              title={workspaceRoot ?? t("shell.chooseWorkspace")}
              className="flex h-7 min-w-0 flex-1 items-center gap-2 rounded px-2 text-left text-[12px] text-ink-2 hover:bg-surface-2 hover:text-ink disabled:opacity-60"
            >
              <FolderClosed size={14} strokeWidth={1.7} className="shrink-0 text-ink-3" />
              <span className="truncate">{workspaceName}</span>
            </button>
            {workspaceRoot ? (
              <button
                type="button"
                disabled={workspaceBusy}
                aria-label={t("shell.disableWorkspace")}
                title={t("shell.disableWorkspace")}
                onClick={() => void chooseWorkspace(true)}
                className="grid h-7 w-7 shrink-0 place-items-center rounded text-ink-3 hover:bg-surface-2 hover:text-ink disabled:opacity-60"
              >
                <Trash2 size={12} />
              </button>
            ) : null}
          </div>
          <button
            type="button"
            onClick={() => setView("settings")}
            aria-current={view === "settings" ? "page" : undefined}
            className={cn(
              "flex h-7 w-full items-center gap-2 rounded px-2 text-left text-[12px] transition-colors",
              view === "settings"
                ? "bg-surface-3 text-ink"
                : "text-ink-2 hover:bg-surface-2 hover:text-ink",
            )}
          >
            <Settings size={14} strokeWidth={1.7} className="shrink-0 text-ink-3" />
            <span className="truncate">{t("shell.nav.settings")}</span>
            {updateAvailable ? <span className="size-1.5 rounded-full bg-accent" /> : null}
          </button>
        </div>
      </div>
    </motion.aside>
  );
}
