import type { LocalModel, RecommendedModel } from "@/ipc/contracts";

/** Full-size download: Q4 family or better. Q2/Q3 and IQ1–IQ3 do not count. */
const MIN_DOWNLOAD_RANK = 4;

/** `model-00001-of-00002.gguf` split suffix. */
const SPLIT_SUFFIX = /-\d{5}-of-\d{5}$/i;

/**
 * One or more quant tokens at the end of a name, with an optional UD prefix
 * (`-UD-Q4_K_XL`) and shell-style sub-variants (`Q4_K_M`, `IQ3_XS`).
 */
const TRAILING_QUANT =
  /(?:[-._ ]+(?:ud[-._ ]?)?(?:iq\d+|q\d+)(?:[_-][a-z0-9]+)*)+$/i;

/** Packaging and instruction-tuning suffixes that do not identify a family. */
const FAMILY_SUFFIX = /[-._ ]+(?:gguf|instruct|it)(?=$|[-._ ])/gi;

/** Hosting prefixes, for names that keep the vendor in the same token. */
const VENDOR_PREFIX =
  /^(?:unsloth|bartowski|qwen|google|meta-llama|deepseek-ai|microsoft|mistralai)[-._ ]+/i;

/** Quant token used for ranking; UD is a repack marker, not a different quant. */
const QUANT_TOKEN =
  /(?:^|[-._\s/\\])(?:ud[-._\s]?)?(iq\d+|q\d+|bf16|f16|f32)(?=$|[-._\s/\\])/gi;

/**
 * Canonical family key used to compare a Hugging Face repository with a local
 * model name. Vendor prefixes, packaging suffixes (`-GGUF`, `-Instruct`) and
 * trailing quant tags are dropped, but architecture markers such as `-VL`
 * stay in the key so Qwen3-4B and Qwen3-VL-4B never collapse together.
 */
export function canonicalModelFamily(value: string): string {
  const base =
    value
      .toLowerCase()
      .replace(/\\/g, "/")
      .split("/")
      .pop() ?? "";
  return base
    .replace(/\.gguf$/i, "")
    .replace(SPLIT_SUFFIX, "")
    .replace(TRAILING_QUANT, "")
    .replace(FAMILY_SUFFIX, "-")
    .replace(VENDOR_PREFIX, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

function rankOf(token: string): number {
  const upper = token.toUpperCase();
  if (upper === "BF16" || upper === "F16") return 16;
  if (upper === "F32") return 32;
  const match = /^(?:IQ|Q)(\d+)/.exec(upper);
  return match ? Number(match[1]) : 0;
}

/** Highest quant tier found in a label, filename or path. Unknown is 0. */
export function quantRank(value: string): number {
  let best = 0;
  for (const match of value.replace(/[\\/]+/g, " ").matchAll(QUANT_TOKEN)) {
    best = Math.max(best, rankOf(match[1] ?? ""));
  }
  return best;
}

/**
 * Quant tier of an installed model. Metadata wins, then the display name, and
 * the path is only a fallback so a Q4 folder cannot mask a Q3 file.
 */
export function modelQuantRank(
  model: Pick<LocalModel, "name" | "quantization" | "path">,
): number {
  const metadata = quantRank(model.quantization ?? "");
  if (metadata > 0) return metadata;
  const name = quantRank(model.name);
  if (name > 0) return name;
  return quantRank(model.path);
}

type RecommendedIdentity = Pick<RecommendedModel, "repo" | "name">;

function homeFamilyKeys(model: LocalModel): string[] {
  return [model.name, model.sourceRepo ?? "", model.path]
    .map(canonicalModelFamily)
    .filter(Boolean);
}

function wantedFamilyKeys(recommended: RecommendedIdentity): Set<string> {
  return new Set(
    [recommended.repo, recommended.name]
      .map(canonicalModelFamily)
      .filter(Boolean),
  );
}

function findMatch(
  recommended: RecommendedIdentity,
  models: readonly LocalModel[],
  accepts: (rank: number) => boolean,
): LocalModel | null {
  const wanted = wantedFamilyKeys(recommended);
  let best: { model: LocalModel; rank: number } | null = null;
  for (const model of models) {
    const rank = modelQuantRank(model);
    if (!accepts(rank)) continue;
    if (best && rank <= best.rank) continue;
    if (!homeFamilyKeys(model).some((key) => wanted.has(key))) continue;
    best = { model, rank };
  }
  return best?.model ?? null;
}

/** The installed model that satisfies a recommended download (Q4 or better). */
export function findRecommendedInstalled(
  recommended: RecommendedIdentity,
  models: readonly LocalModel[],
): LocalModel | null {
  return findMatch(recommended, models, (rank) => rank >= MIN_DOWNLOAD_RANK);
}

/** Same family, but only a Q2/Q3 or IQ1–IQ3 copy is installed. */
export function findRecommendedLowQuant(
  recommended: RecommendedIdentity,
  models: readonly LocalModel[],
): LocalModel | null {
  return findMatch(
    recommended,
    models,
    (rank) => rank > 0 && rank < MIN_DOWNLOAD_RANK,
  );
}

/** True when a local copy of the same family already satisfies the download. */
export function isRecommendedDownloaded(
  recommended: RecommendedIdentity,
  models: readonly LocalModel[],
): boolean {
  return findRecommendedInstalled(recommended, models) !== null;
}
