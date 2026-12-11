import { invoke } from "@tauri-apps/api/core";
import { create } from "zustand";
import { isTauri } from "@/ipc/client";

export interface UpdateResult {
  checkedAt: number;
  version: string;
  available: boolean;
  url: string;
}

interface State {
  result: UpdateResult | null;
  busy: boolean;
  failed: boolean;
  check: (force: boolean) => Promise<void>;
  restore: () => Promise<void>;
}

export const useUpdates = create<State>((set, get) => ({
  result: null,
  busy: false,
  failed: false,
  restore: async () => {
    if (!isTauri()) return;
    try { set({ result: await invoke<UpdateResult | null>("cached_updates") }); } catch { /* No cached status. */ }
  },
  check: async (force) => {
    if (!isTauri() || get().busy) return;
    set({ busy: true, failed: false });
    try {
      const result = await invoke<UpdateResult>("check_updates", { force });
      set({ result, failed: false });
    } catch { set({ failed: true }); }
    finally { set({ busy: false }); }
  },
}));
