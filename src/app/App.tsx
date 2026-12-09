import { MotionConfig } from "framer-motion";
import { ConfirmProvider } from "@/components/ConfirmProvider";
import { useUi } from "@/store/ui";
import type { UiScale } from "@/ipc/contracts";
import { I18nProvider, resolveLocale } from "@/i18n";
import { AppShell } from "./shell/AppShell";

const SCALE: Record<UiScale, number> = {
  compact: 0.92,
  normal: 1,
  large: 1.12,
};

export function App() {
  const uiScale = useUi((state) => state.settings.uiScale);
  const language = useUi((state) => state.settings.language);
  const scale = SCALE[uiScale] ?? 1;

  return (
    <I18nProvider locale={resolveLocale(language)}>
      <MotionConfig reducedMotion="user">
        <div
          className="h-full overflow-hidden"
          style={{
            width: `${100 / scale}%`,
            height: `${100 / scale}%`,
            transform: `scale(${scale})`,
            transformOrigin: "top left",
          }}
        >
          <ConfirmProvider>
            <AppShell />
          </ConfirmProvider>
        </div>
      </MotionConfig>
    </I18nProvider>
  );
}
