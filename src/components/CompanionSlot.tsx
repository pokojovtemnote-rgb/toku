import { TokuCompanion, type CompanionState } from "./TokuCompanion";

export function CompanionSlot({
  state = "idle",
  size = 34,
  tokS,
  progress,
  track,
  className,
}: {
  state?: CompanionState;
  size?: number;
  tokS?: number;
  progress?: number;
  track?: boolean;
  className?: string;
}) {
  return (
    <TokuCompanion
      state={state}
      size={size}
      tokS={tokS}
      progress={progress}
      track={track}
      className={className}
    />
  );
}
