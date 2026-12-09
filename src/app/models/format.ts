import { getActiveLocale, tr } from "@/i18n";
import type { HfSearchResult, ModelFile } from "@/ipc/contracts";

export interface QuantGroup {
  key: string;
  quantization: string;
  files: ModelFile[];
  sizeBytes: number;
}

export function displayName(name: string): string {
  return name.replace(/-GGUF$/i, "");
}

/** Strips the Windows verbatim prefix for display only. */
export function displayPath(path: string): string {
  return path.replace(/^\\\\\?\\/, "");
}

/** One decimal, using the separator of the active locale. */
function oneDecimal(value: number): string {
  return new Intl.NumberFormat(getActiveLocale(), {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  }).format(value);
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${oneDecimal(bytes / 1024 ** 3)} ${tr("common.gb")}`;
  if (bytes >= 1024 ** 2)
    return `${Math.round(bytes / 1024 ** 2)} ${tr("common.mb")}`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} ${tr("common.kb")}`;
  return `${bytes} ${tr("common.bytes")}`;
}

export function compactCount(value: number): string {
  if (value >= 1_000_000) return `${oneDecimal(value / 1_000_000)}${tr("models.compactM")}`;
  if (value >= 1_000) return `${oneDecimal(value / 1_000)}${tr("models.compactK")}`;
  return String(value);
}

export function repoName(repo: string): string {
  return repo.split("/")[1] ?? repo;
}

export function isMoe(result: HfSearchResult): boolean {
  return result.tags.some(
    (tag) => tag.includes("moe") || tag.includes("a3b") || tag.includes("a22b"),
  );
}

export function isVision(result: HfSearchResult): boolean {
  return result.tags.some(
    (tag) => tag.includes("vision") || tag.includes("image-text"),
  );
}

export function quantGroups(files: ModelFile[]): QuantGroup[] {
  const map = new Map<string, ModelFile[]>();
  for (const file of files) {
    if (file.kind !== "model") continue;
    if (!file.filename.toLowerCase().endsWith(".gguf")) continue;
    // Match the native Hugging Face assessment's quant IDs.
    const key = file.filename.slice(0, -5).replace(/-\d{5}(?=-of-\d{5}$)/, "");
    const bucket = map.get(key);
    if (bucket) bucket.push(file);
    else map.set(key, [file]);
  }

  return [...map.entries()]
    .map(([key, groupFiles]) => {
      const sorted = [...groupFiles].sort(
        (left, right) => (left.splitIndex ?? 1) - (right.splitIndex ?? 1),
      );
      const quantization =
        sorted[0]?.quantization ??
        key.split("-").filter((part) => part.includes("Q") || part.includes("BF")).pop() ??
        "GGUF";
      return {
        key,
        quantization,
        files: sorted,
        sizeBytes: sorted.reduce((sum, file) => sum + file.sizeBytes, 0),
      };
    })
    .sort((left, right) => left.sizeBytes - right.sizeBytes);
}

const AUX_FILE = /(^|\/)(mtp|imatrix|engram)[-_/]/i;

/** Groups split shards and drops auxiliary files and tiny draft weights. */
export function visibleGroups(files: ModelFile[]): QuantGroup[] {
  const groups = quantGroups(files.filter((file) => !AUX_FILE.test(file.filename)));
  if (groups.length === 0) return groups;
  const largest = Math.max(...groups.map((group) => group.sizeBytes));
  return groups.filter((group) => group.sizeBytes >= largest * 0.1);
}

export function mmprojFiles(files: ModelFile[]): ModelFile[] {
  return files
    .filter((file) => file.kind === "mmproj")
    .sort((left, right) => left.sizeBytes - right.sizeBytes);
}
