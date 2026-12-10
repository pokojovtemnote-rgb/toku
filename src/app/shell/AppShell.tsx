import { lazy, Suspense, useDeferredValue, useEffect, useState } from "react";
import { ipc, isTauri } from "@/ipc/client";
import { useT } from "@/i18n";
import { useUi } from "@/store/ui";

import { Sidebar } from "./Sidebar";
import { TopBar } from "./TopBar";
import { StatusBar } from "./StatusBar";
import { TelemetryDock } from "./TelemetryDock";
import { ChatView } from "@/app/chat/ChatView";
import { ActiveDownloads } from "@/features/downloads/ActiveDownloads";
import { CommandPalette } from "./CommandPalette";

const Onboarding = lazy(() =>
  import("@/app/onboarding/Onboarding").then((module) => ({
    default: module.Onboarding,
  })),
);
const ModelsView = lazy(() =>
  import("@/app/models/ModelsView").then(({ ModelsView }) => ({ default: ModelsView })),
);
const SettingsView = lazy(() =>
  import("@/app/settings/SettingsView").then(({ SettingsView }) => ({ default: SettingsView })),
);

export function AppShell() {
  const t = useT();
  const view = useUi((s) => s.view);
  const displayedView = useDeferredValue(view);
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
            <main className="min-w-0 flex-1 overflow-hidden" aria-busy={displayedView !== view}>
              <Suspense fallback={
                <div role="status" className="m-4 text-sm text-ink-3">
                  {t("common.loading")}
                </div>
              }>
                {displayedView === "chat" ? <ChatView /> : null}
                {displayedView === "models" ? <ModelsView /> : null}
                {displayedView === "settings" ? <SettingsView /> : null}
              </Suspense>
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
