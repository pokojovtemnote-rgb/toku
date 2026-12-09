import { lazy, Suspense, useEffect, useState } from "react";
import { motion } from "framer-motion";
import { ipc, isTauri } from "@/ipc/client";
import { fade } from "@/lib/motion";
import { useUi } from "@/store/ui";

const Onboarding = lazy(() =>
  import("@/app/onboarding/Onboarding").then((module) => ({
    default: module.Onboarding,
  })),
);
import { Sidebar } from "./Sidebar";
import { TopBar } from "./TopBar";
import { StatusBar } from "./StatusBar";
import { TelemetryDock } from "./TelemetryDock";
import { ChatView } from "@/app/chat/ChatView";
import { ModelsView } from "@/app/models/ModelsView";
import { SettingsView } from "@/app/settings/SettingsView";
import { ActiveDownloads } from "@/features/downloads/ActiveDownloads";
import { CommandPalette } from "./CommandPalette";

export function AppShell() {
  const view = useUi((s) => s.view);
  const settings = useUi((s) => s.settings);
  const setSettings = useUi((s) => s.setSettings);
  const setHardware = useUi((s) => s.setHardware);
  const loadChats = useUi((s) => s.loadChats);
  const loadWorkspace = useUi((s) => s.loadWorkspace);
  const setProviders = useUi((s) => s.setProviders);
  const setEngineStatus = useUi((s) => s.setEngineStatus);
  const [settingsReady, setSettingsReady] = useState(false);

  useEffect(() => {
    let alive = true;
    ipc
      .settingsGet()
      .then((settings) => {
        if (alive) setSettings(settings);
      })
      .catch(() => {
        /* First run without a database keeps built-in defaults. */
      })
      .finally(() => {
        if (alive) setSettingsReady(true);
      });
    return () => {
      alive = false;
    };
  }, [setSettings]);

  useEffect(() => {
    let alive = true;
    ipc
      .hardwareDetect()
      .then((report) => {
        if (alive) setHardware(report);
      })
      .catch(() => {
        /* A failed probe leaves the UI in its CPU-only explanation. */
      });
    return () => {
      alive = false;
    };
  }, [setHardware]);

  useEffect(() => {
    let alive = true;
    void loadChats();
    void loadWorkspace();
    ipc
      .providersList()
      .then((providers) => {
        if (alive) setProviders(providers);
      })
      .catch(() => {
        /* Providers are optional until the user connects one. */
      });
    return () => {
      alive = false;
    };
  }, [loadChats, loadWorkspace, setProviders]);

  useEffect(() => {
    let alive = true;
    ipc
      .engineStatus()
      .then((status) => {
        if (alive) setEngineStatus(status);
      })
      .catch(() => {
        /* Engine status is optional until an engine is installed. */
      });
    return () => {
      alive = false;
    };
  }, [setEngineStatus]);

  useEffect(() => {
    const focusComposer = () => {
      window.setTimeout(
        () =>
          document
            .querySelector<HTMLTextAreaElement>("[data-composer-input]")
            ?.focus(),
        50,
      );
    };

    const onKeyDown = (event: KeyboardEvent) => {
      const state = useUi.getState();
      const mod = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();

      if (event.key === "Escape") {
        if (state.streaming) {
          event.preventDefault();
          void state.abortChat();
          return;
        }
        if (state.commandOpen) {
          event.preventDefault();
          state.setCommandOpen(false);
          return;
        }
        state.setTelemetryOpen(false);
        return;
      }

      if (mod && key === "n") {
        event.preventDefault();
        state.newChat();
        focusComposer();
        return;
      }

      if (mod && key === "k") {
        event.preventDefault();
        state.setCommandOpen(!state.commandOpen);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  if (!settingsReady) {
    return <div className="h-full bg-canvas" />;
  }

  if (!settings.onboardingCompleted && isTauri()) {
    return (
      <Suspense fallback={<div className="h-full bg-canvas" />}>
        <Onboarding />
      </Suspense>
    );
  }

  return (
    <div className="flex h-full flex-col overflow-hidden bg-canvas">
      <div className="flex min-h-0 flex-1">
        <Sidebar />
        <div className="flex min-w-0 flex-1 flex-col">
          <TopBar />
          <div className="flex min-h-0 flex-1">
            <main className="min-w-0 flex-1 overflow-hidden">
              <motion.div
                key={view}
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                transition={fade}
                className="h-full"
              >
                {view === "chat" ? <ChatView /> : null}
                {view === "models" ? <ModelsView /> : null}
                {view === "settings" ? <SettingsView /> : null}
              </motion.div>
            </main>
            <TelemetryDock />
          </div>
        </div>
      </div>
      <ActiveDownloads />
      <CommandPalette />
      <StatusBar />
    </div>
  );
}
