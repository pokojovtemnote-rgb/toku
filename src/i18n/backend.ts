import type { PlanReason } from "@/ipc/contracts";
import { getActiveLocale, tr } from "./index";

const CYRILLIC = /[\u0400-\u04FF]/;

export function localizePlanReason(reason: PlanReason): string {
  switch (reason.code) {
    case "contextReduced": {
      const format = new Intl.NumberFormat(getActiveLocale());
      return tr("models.planContextReduced", {
        requested: format.format(reason.requested),
        actual: format.format(reason.actual),
      });
    }
    case "memoryTight":
      return tr("models.planMemoryTight");
    case "moeUnsupported":
      return tr("models.planMoeUnsupported");
    case "gpuUnavailable":
      return tr("models.planGpuUnavailable");
    case "layersOffloaded":
      return tr("models.planLayersOffloaded", {
        gpuLayers: reason.gpuLayers,
        totalLayers: reason.totalLayers,
      });
    case "moeOffloaded":
      return tr("models.planMoeOffloaded", { cpuLayers: reason.cpuLayers });
    case "cpuProfile":
      return tr("models.planCpuProfile");
  }
}

/** Neutral English text for a backend note that is only authored in Russian. */
export function localizeBackendNote(note: string): string {
  if (getActiveLocale() !== "en" || !CYRILLIC.test(note)) return note;
  return "Estimated from the file size; the exact plan appears after download.";
}

/** Guard for raw backend error strings rendered outside `toAppError`. */
export function localizeBackendError(message: string | null): string | null {
  if (!message) return message;
  if (getActiveLocale() !== "en" || !CYRILLIC.test(message)) return message;
  return "The engine reported an error. Check the log and try again.";
}

export function hasCyrillic(text: string): boolean {
  return CYRILLIC.test(text);
}
