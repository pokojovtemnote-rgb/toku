import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useT } from "@/i18n";
import { toAppError } from "@/ipc/client";
import type { LocalModel } from "@/ipc/contracts";
import { useUi } from "@/store/ui";
import { formatBytes } from "./format";

export function ScanModels() {
  const t = useT();
  const [folder, setFolder] = useState<string | null>(null);
  const [items, setItems] = useState<LocalModel[] | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const scan = async (path: string | null) => {
    setBusy(true);
    setError(null);
    try {
      const result = await invoke<LocalModel[]>("models_scan", { folder: path });
      setFolder(path);
      setItems(result);
      setSelected(result.map((model) => model.path));
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally { setBusy(false); }
  };
  const link = async () => {
    setBusy(true);
    try {
      await invoke("models_link", { paths: selected, folder });
      const models = await invoke<LocalModel[]>("models_list");
      useUi.getState().setModels(models);
      setItems(null);
    } catch (cause) { setError(toAppError(cause).message); }
    finally { setBusy(false); }
  };
  return <section className="border-b border-line p-3 text-xs">
    <div className="flex flex-wrap gap-2">
      <button type="button" disabled={busy} onClick={() => void scan(null)} className="rounded border border-line px-3 py-1 text-ink-2 hover:bg-surface-3">{t("models.scan")}</button>
      <button type="button" disabled={busy} onClick={() => void (async () => {
        const path = await open({ directory: true, multiple: false });
        if (typeof path === "string") await scan(path);
      })()} className="rounded border border-line px-3 py-1 text-ink-2 hover:bg-surface-3">{t("models.scanFolder")}</button>
    </div>
    {error ? <p role="alert" className="mt-2 text-ink-2">{error}</p> : null}
    {items ? <div className="mt-2 space-y-2">
      {items.length === 0 ? <p className="text-ink-3">{t("models.scanEmpty")}</p> : null}
      {items.map((model) => <label key={model.path} className="flex items-center gap-2 text-ink-2">
        <input type="checkbox" checked={selected.includes(model.path)} onChange={(event) => setSelected((current) => event.target.checked ? [...current, model.path] : current.filter((p) => p !== model.path))} />
        <span>{model.name} · {t(model.source === "external:lmstudio" ? "models.source.lmstudio" : model.source === "external:ollama" ? "models.source.ollama" : "models.source.folder")} · {model.quantization ?? "GGUF"} · {formatBytes(model.sizeBytes)}</span>
      </label>)}
      <button type="button" disabled={busy || selected.length === 0} onClick={() => void link()} className="rounded bg-accent px-3 py-1 text-white disabled:opacity-50">{t("models.scanImport")}</button>
    </div> : null}
  </section>;
}
