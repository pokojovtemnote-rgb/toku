import { useEffect, useState } from "react";
import { Select } from "@/components/Select";
import { useT } from "@/i18n";
import type { TKey } from "@/i18n";
import { isTauri } from "@/ipc/client";
import { desktop } from "@/ipc/desktop";
import type { DesktopPreferences, DesktopStatus, HotkeyPreset, HotkeyStatus } from "@/ipc/desktop";
import { SettingRow, SettingsCard, SettingsSwitch } from "./SettingsCard";

const PRESETS: { value: HotkeyPreset; label: string }[] = [
  { value: "altSpace", label: "Alt+Space" },
  { value: "ctrlShiftSpace", label: "Ctrl+Shift+Space" },
  { value: "ctrlAltSpace", label: "Ctrl+Alt+Space" },
];

const STATUS_KEYS: Record<HotkeyStatus, TKey> = {
  registered: "settings.desktop.registered",
  conflict: "settings.desktop.conflict",
  disabled: "settings.desktop.disabled",
  unavailable: "settings.desktop.unavailable",
};

export function DesktopSettings() {
  const t = useT();
  const native = isTauri();
  const [status, setStatus] = useState<DesktopStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (!native) return;
    let active = true;
    const unlisten = desktop.onTrayStatus((trayAvailable) => {
      if (active) setStatus((current) => current && { ...current, trayAvailable });
    });
    void unlisten.catch(() => {});
    void desktop.status()
      .then((result) => {
        if (active) setStatus(result);
      })
      .catch(() => {
        if (active) setFailed(true);
      });
    return () => {
      active = false;
      void unlisten.then((stop) => stop(), () => {});
    };
  }, [native]);

  const save = async (patch: Partial<DesktopPreferences>) => {
    if (!status || busy) return;
    setBusy(true);
    setFailed(false);
    try {
      setStatus(await desktop.save({ ...status.settings, ...patch }));
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  };

  const disabled = status === null || busy;
  const preset = status?.settings.hotkeyPreset ?? "altSpace";
  return (
    <SettingsCard label={t("settings.desktop.section")}>
      <SettingRow
        title={t("settings.desktop.hotkey")}
        description={t("settings.desktop.hotkeyDesc")}
      >
        <SettingsSwitch
          checked={status?.settings.hotkeyEnabled ?? true}
          disabled={disabled}
          label={t("settings.desktop.hotkey")}
          onChange={(hotkeyEnabled) => void save({ hotkeyEnabled })}
        />
      </SettingRow>
      <SettingRow title={t("settings.desktop.preset")}>
        {disabled ? (
          <span className="font-mono text-[11px] text-ink-3">
            {PRESETS.find(({ value }) => preset === value)?.label}
          </span>
        ) : (
          <Select
            value={preset}
            options={PRESETS}
            label={t("settings.desktop.preset")}
            onChange={(value) => {
              const selected = PRESETS.find((item) => item.value === value);
              if (selected) void save({ hotkeyPreset: selected.value });
            }}
            className="w-40 font-mono"
          />
        )}
      </SettingRow>
      <SettingRow title={t("settings.desktop.status")}>
        <span
          role="status"
          className={status?.hotkeyStatus === "conflict" ? "text-[11.5px] text-amber-300" : "text-[11.5px] text-ink-2"}
        >
          {status ? t(STATUS_KEYS[status.hotkeyStatus]) : t(native && !failed ? "common.loading" : "settings.desktop.unavailable")}
        </span>
      </SettingRow>
      <SettingRow
        title={t("settings.desktop.closeToTray")}
        description={t(status?.trayAvailable === false ? "settings.desktop.trayUnavailable" : "settings.desktop.closeToTrayDesc")}
      >
        <SettingsSwitch
          checked={status?.settings.closeToTray ?? false}
          disabled={disabled}
          label={t("settings.desktop.closeToTray")}
          onChange={(closeToTray) => void save({ closeToTray })}
        />
      </SettingRow>
      {failed ? (
        <p role="alert" className="border-t border-line py-3 text-[11.5px] text-ink-2">
          {t("settings.desktop.failed")}
        </p>
      ) : null}
    </SettingsCard>
  );
}
