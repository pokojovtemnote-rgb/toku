import { useUi } from "@/store/ui";
import { displayName } from "@/app/models/format";

/** Display name of the active local or external model, or null when none is chosen. */
export function useModelName(): string | null {
  return useUi((state) => {
    if (state.activeTarget) {
      return displayName(
        state.activeTarget.kind === "local"
          ? state.activeTarget.modelName
          : state.activeTarget.modelName,
      );
    }
    if (!state.selectedModelId) return null;
    const model = state.models.find((item) => item.id === state.selectedModelId);
    return model ? displayName(model.name) : null;
  });
}
