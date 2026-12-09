import { getActiveLocale } from "./index";

const CYRILLIC = /[\u0400-\u04FF]/;

/**
 * The Rust backend authors human-readable strings in Russian. In the English
 * UI we never surface them: known launch-plan reasons are re-rendered from
 * their ASCII anchors and numbers, everything else falls back to a neutral
 * English sentence. The Russian UI keeps the original backend text.
 */
export function localizePlanReason(reason: string): string {
  if (getActiveLocale() !== "en" || !CYRILLIC.test(reason)) return reason;

  const ctx = reason.match(/ctx\s+(\d+)\s+.*?\s(\d+)/);
  if (ctx) {
    return `Context reduced from ${ctx[1]} to ${ctx[2]} to fit memory.`;
  }

  if (reason.includes("-n-cpu-moe")) {
    return "The engine does not support -n-cpu-moe; GPU layers were reduced.";
  }

  if (reason.startsWith("VRAM:")) {
    const layers = reason.match(/(\d+)\s+.*?\s(\d+)/);
    if (layers) return `VRAM: ${layers[1]} of ${layers[2]} layers fit on the GPU.`;
    return "VRAM is too small for the full GPU profile.";
  }

  if (reason.startsWith("MoE:")) {
    const experts = reason.match(/MoE:\s*(\d+)/);
    if (experts) {
      return `MoE: ${experts[1]} expert layers on CPU (-ncmoe), the rest on GPU.`;
    }
    return "MoE experts are offloaded to system RAM.";
  }

  if (reason.startsWith("RAM:")) {
    const memory = reason.match(/([\d.]+)\s+.*?\s([\d.]+)/);
    if (memory) return `RAM: ${memory[1]} GiB required, ${memory[2]} GiB available.`;
    return "System RAM is not sufficient for this model.";
  }

  return "The launch plan was adjusted to fit the available memory.";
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
