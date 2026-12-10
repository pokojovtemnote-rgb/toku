import type { ConfirmFn } from "@/components/ConfirmProvider";
import { tr } from "@/i18n";
import { ipc, toAppError } from "@/ipc/client";

function confirmForce(confirm: ConfirmFn) {
  return confirm({
    title: tr("models.forceTitle"),
    description: tr("models.forceWarning"),
    confirmLabel: tr("models.forceStart"),
    initialFocus: "cancel",
  });
}

export async function startModel(
  modelId: string,
  confirm: ConfirmFn,
  stopCurrent?: () => Promise<void>,
) {
  let approved = false;
  if (stopCurrent) {
    // A rejected switch should leave the current engine running.
    const preview = await ipc.modelPlan(modelId);
    if (preview.force) {
      approved = await confirmForce(confirm);
      if (!approved) return null;
    }
    await stopCurrent();
  }
  try {
    return await ipc.engineStart(modelId, approved);
  } catch (error) {
    if (toAppError(error).code !== "engine_force_confirmation") throw error;
  }
  return (await confirmForce(confirm)) ? ipc.engineStart(modelId, true) : null;
}
