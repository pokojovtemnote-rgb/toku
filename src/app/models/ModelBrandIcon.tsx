import qwen from "@lobehub/icons-static-svg/icons/qwen-color.svg";
import deepseek from "@lobehub/icons-static-svg/icons/deepseek-color.svg";
import meta from "@lobehub/icons-static-svg/icons/meta-color.svg";
import gemma from "@lobehub/icons-static-svg/icons/gemma-color.svg";
import mistral from "@lobehub/icons-static-svg/icons/mistral-color.svg";
import microsoft from "@lobehub/icons-static-svg/icons/microsoft-color.svg";
import zhipu from "@lobehub/icons-static-svg/icons/zhipu-color.svg";
import kimi from "@lobehub/icons-static-svg/icons/kimi-color.svg";
import yi from "@lobehub/icons-static-svg/icons/yi-color.svg";
import cohere from "@lobehub/icons-static-svg/icons/cohere-color.svg";
import minimax from "@lobehub/icons-static-svg/icons/minimax-color.svg";
import nvidia from "@lobehub/icons-static-svg/icons/nvidia-color.svg";
import openai from "@lobehub/icons-static-svg/icons/openai.svg";
import grok from "@lobehub/icons-static-svg/icons/grok.svg";
import huggingface from "@lobehub/icons-static-svg/icons/huggingface-color.svg";
import { cn } from "@/lib/cn";

type Brand =
  | "qwen"
  | "deepseek"
  | "meta"
  | "gemma"
  | "mistral"
  | "microsoft"
  | "zhipu"
  | "kimi"
  | "yi"
  | "cohere"
  | "minimax"
  | "nvidia"
  | "openai"
  | "grok"
  | "huggingface";

const ICONS: Record<Brand, string> = {
  qwen,
  deepseek,
  meta,
  gemma,
  mistral,
  microsoft,
  zhipu,
  kimi,
  yi,
  cohere,
  minimax,
  nvidia,
  openai,
  grok,
  huggingface,
};

const LABELS: Record<Brand, string> = {
  qwen: "Qwen",
  deepseek: "DeepSeek",
  meta: "Llama · Meta",
  gemma: "Gemma",
  mistral: "Mistral",
  microsoft: "Phi · Microsoft",
  zhipu: "GLM · Zhipu",
  kimi: "Kimi · Moonshot",
  yi: "Yi · 01.AI",
  cohere: "Cohere",
  minimax: "MiniMax",
  nvidia: "Nemotron · NVIDIA",
  openai: "OpenAI",
  grok: "Grok · xAI",
  huggingface: "Hugging Face",
};

const MONO: Brand[] = ["openai", "grok"];

export function brandFor(name: string): Brand {
  const value = name.toLowerCase();
  if (value.includes("qwen") || value.includes("qwq")) return "qwen";
  if (value.includes("deepseek")) return "deepseek";
  if (value.includes("llama") || value.includes("meta-llama")) return "meta";
  if (value.includes("gemma")) return "gemma";
  if (
    value.includes("mistral") ||
    value.includes("mixtral") ||
    value.includes("codestral") ||
    value.includes("devstral")
  ) {
    return "mistral";
  }
  if (/(^|[-_/])phi/.test(value)) return "microsoft";
  if (
    value.includes("glm") ||
    value.includes("chatglm") ||
    value.includes("zhipu")
  ) {
    return "zhipu";
  }
  if (value.includes("kimi") || value.includes("moonshot")) return "kimi";
  if (value.includes("yi-") || value.includes("01-ai")) return "yi";
  if (value.includes("cohere") || value.includes("command-r")) return "cohere";
  if (value.includes("minimax")) return "minimax";
  if (value.includes("nemotron") || value.includes("nvidia")) return "nvidia";
  if (value.includes("gpt-oss") || value.includes("openai")) return "openai";
  if (value.includes("grok") || value.includes("xai")) return "grok";
  return "huggingface";
}

export function ModelBrandIcon({
  name,
  size = 20,
  className,
}: {
  name: string;
  size?: number;
  className?: string;
}) {
  const brand = brandFor(name);
  return (
    <img
      src={ICONS[brand]}
      width={size}
      height={size}
      alt=""
      aria-hidden="true"
      data-brand={brand}
      draggable={false}
      title={LABELS[brand]}
      style={MONO.includes(brand) ? { filter: "invert(1)" } : undefined}
      className={cn("shrink-0 object-contain", className)}
    />
  );
}
