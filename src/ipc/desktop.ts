import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type HotkeyPreset = "altSpace" | "ctrlShiftSpace" | "ctrlAltSpace";
export type HotkeyStatus = "registered" | "conflict" | "disabled" | "unavailable";

export interface DesktopPreferences {
  hotkeyEnabled: boolean;
  hotkeyPreset: HotkeyPreset;
  closeToTray: boolean;
}

export interface DesktopStatus {
  settings: DesktopPreferences;
  hotkeyStatus: HotkeyStatus;
  trayAvailable: boolean;
}

export const desktop = {
  status: () => invoke<DesktopStatus>("desktop_settings_get"),
  save: (settings: DesktopPreferences) => invoke<DesktopStatus>("desktop_settings_set", { settings }),
  setTrayLabels: (labels: { toggle: string; newChat: string; quit: string }) =>
    invoke<boolean>("desktop_set_tray_labels", { labels }),
  quit: () => invoke<void>("desktop_quit"),
  onFocusComposer: (focus: () => void) => listen("toku-desktop-focus-composer", focus),
  onNewChat: (newChat: () => void) => listen("toku-desktop-new-chat", newChat),
  onTrayStatus: (change: (available: boolean) => void) =>
    listen<boolean>("toku-desktop-tray-status", ({ payload }) => change(payload)),
};
