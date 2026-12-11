import { useUpdates } from "@/store/updates";
import { lazy, Suspense, useDeferredValue, useEffect, useState } from "react";
import { ipc, isTauri } from "@/ipc/client";
import { desktop } from "@/ipc/desktop";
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
  const [focusRequested, setFocusRequested] = useState(false);
  useEffect(() => { if (settingsReady) { if (settings.autoUpdateCheck) void useUpdates.getState().check(false); else void useUpdates.getState().restore(); } }, [settingsReady, settings.autoUpdateCheck]);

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
    if (!settingsReady || !isTauri()) return;
    void desktop.setTrayLabels({
      toggle: t("settings.desktop.trayToggle"),
      newChat: t("shell.newChat"),
      quit: t("settings.desktop.trayQuit"),
    }).catch(() => {});
  }, [settingsReady, t]);

  useEffect(() => {
    if (!focusRequested || displayedView !== "chat" || !settingsReady || (isTauri() && !settings.onboardingCompleted)) return;
    const frame = window.requestAnimationFrame(() => {
      const composer = document.querySelector<HTMLTextAreaElement>("[data-composer-input]");
      composer?.focus({ preventScroll: true });
      setFocusRequested(false);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [displayedView, focusRequested, settings.onboardingCompleted, settingsReady]);

  useEffect(() => {
    const focusComposer = () => {
      useUi.getState().setView("chat");
      setFocusRequested(true);
    };
    const newChat = () => {
      useUi.getState().newChat();
      focusComposer();
    };
    const listeners = isTauri()
      ? [desktop.onFocusComposer(focusComposer), desktop.onNewChat(newChat)]
      : [];
    for (const listener of listeners) void listener.catch(() => {});

    const onKeyDown = (event: KeyboardEvent) => {
      const state = useUi.getState();
      const mod = event.metaKey || event.ctrlKey;
      const key = event.key.toLowerCase();

      if (event.key === "Escape" && state.commandOpen) {
        event.preventDefault();
        state.setCommandOpen(false);
        return;
      }

      if (mod && key === "q" && isTauri()) {
        event.preventDefault();
        if (!event.repeat) void desktop.quit().catch(() => {});
        return;
      }

      if (mod && key === "n") {
        event.preventDefault();
        newChat();
        return;
      }

      if (mod && key === "k") {
        event.preventDefault();
        state.setCommandOpen(!state.commandOpen);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      for (const listener of listeners) void listener.then((stop) => stop(), () => {});
    };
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
