import { Activity, PanelLeft } from "lucide-react";
import { IconButton } from "@/components/IconButton";
import { useT } from "@/i18n";
import { useUi } from "@/store/ui";
import { ModelSelector } from "./ModelSelector";

export function TopBar() {
  const t = useT();
  const view = useUi((s) => s.view);
  const sidebarOpen = useUi((s) => s.sidebarOpen);
  const toggleSidebar = useUi((s) => s.toggleSidebar);
  const telemetryOpen = useUi((s) => s.telemetryOpen);
  const toggleTelemetry = useUi((s) => s.toggleTelemetry);
  const activeChatId = useUi((s) => s.activeChatId);
  const chats = useUi((s) => s.chats);
  const activeChat = chats.find((chat) => chat.id === activeChatId) ?? null;

  return (
    <header className="grid h-11 shrink-0 grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2 border-b border-line px-3">
      <div className="flex min-w-0 items-center gap-1.5">
        {!sidebarOpen ? (
          <IconButton
            label={t("shell.expandSidebar")}
            onClick={toggleSidebar}
            className="h-6 w-6"
          >
            <PanelLeft size={14} strokeWidth={1.8} />
          </IconButton>
        ) : null}
        {view === "chat" && activeChat ? (
          <span className="truncate text-[12px] text-ink-2">
            {activeChat.title}
          </span>
        ) : null}
      </div>

      <div className="flex min-w-0 justify-center">
        <ModelSelector />
      </div>

      <div className="flex min-w-0 items-center justify-end">
        <IconButton
          label={t("shell.telemetry")}
          active={telemetryOpen}
          onClick={toggleTelemetry}
          className="h-6 w-6"
        >
          <Activity size={14} strokeWidth={1.8} />
        </IconButton>
      </div>
    </header>
  );
}
