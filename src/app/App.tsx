import { MotionConfig } from "framer-motion";
import { useUi } from "@/store/ui";
import type { UiScale } from "@/ipc/contracts";
import { AppShell } from "./shell/AppShell";

const SCALE: Record<UiScale, number> = {
  compact: 0.92,
  normal: 1,
  large: 1.12,
};

export function App() {
  const uiScale = useUi((state) => state.settings.uiScale);
  const scale = SCALE[uiScale] ?? 1;

  return (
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
        <AppShell />
      </div>
    </MotionConfig>
  );
}
