import type { ComponentType } from "react";
import {
  Anthropic,
  DeepSeek,
  Fireworks,
  Gemini,
  Groq,
  Kimi,
  Mistral,
  Ollama,
  OpenAI,
  OpenRouter,
  Qwen,
  Together,
  XAI,
  Zhipu,
} from "@lobehub/icons";
import { Plug, SquareCode } from "lucide-react";
import type { ProviderProtocol } from "@/ipc/contracts";
import type { SettingsKey } from "@/i18n/settings";

export interface ProviderPreset {
  id: string;
  name: string;
  labelKey?: SettingsKey;
  descriptionKey?: SettingsKey;
  baseUrl: string;
  protocol: ProviderProtocol;
  icon: ComponentType<{ size?: number; className?: string }>;
  keyless?: boolean;
}

export const PROVIDER_PRESETS: ProviderPreset[] = [
  {
    id: "openai",
    name: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    protocol: "openai",
    icon: OpenAI,
  },
  {
    id: "anthropic",
    name: "Anthropic",
    baseUrl: "https://api.anthropic.com/v1",
    protocol: "anthropic",
    icon: Anthropic,
  },
  {
    id: "gemini",
    name: "Google Gemini",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    protocol: "openai",
    icon: Gemini,
  },
  {
    id: "deepseek",
    name: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    protocol: "openai",
    icon: DeepSeek,
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    protocol: "openai",
    icon: OpenRouter,
  },
  {
    id: "opencode-go",
    name: "OpenCode Go",
    baseUrl: "https://opencode.ai/zen/go/v1",
    protocol: "openai",
    icon: SquareCode,
  },
  {
    id: "groq",
    name: "Groq",
    baseUrl: "https://api.groq.com/openai/v1",
    protocol: "openai",
    icon: Groq,
  },
  {
    id: "xai",
    name: "xAI (Grok)",
    baseUrl: "https://api.x.ai/v1",
    protocol: "openai",
    icon: XAI,
  },
  {
    id: "mistral",
    name: "Mistral",
    baseUrl: "https://api.mistral.ai/v1",
    protocol: "openai",
    icon: Mistral,
  },
  {
    id: "qwen",
    name: "Qwen / DashScope",
    baseUrl: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
    protocol: "openai",
    icon: Qwen,
  },
  {
    id: "kimi",
    name: "Moonshot / Kimi",
    baseUrl: "https://api.moonshot.ai/v1",
    protocol: "openai",
    icon: Kimi,
  },
  {
    id: "glm",
    name: "Zhipu / GLM",
    baseUrl: "https://api.z.ai/api/paas/v4",
    protocol: "openai",
    icon: Zhipu,
  },
  {
    id: "together",
    name: "Together AI",
    baseUrl: "https://api.together.xyz/v1",
    protocol: "openai",
    icon: Together,
  },
  {
    id: "fireworks",
    name: "Fireworks AI",
    baseUrl: "https://api.fireworks.ai/inference/v1",
    protocol: "openai",
    icon: Fireworks,
  },
  {
    id: "ollama",
    name: "Ollama",
    baseUrl: "http://127.0.0.1:11434/v1",
    protocol: "openai",
    icon: Ollama,
    keyless: true,
    descriptionKey: "providers.preset.ollamaNote",
  },
  {
    id: "custom",
    name: "OpenAI-compatible",
    labelKey: "providers.preset.custom",
    baseUrl: "",
    protocol: "openai",
    icon: Plug,
    keyless: true,
    descriptionKey: "providers.preset.customNote",
  },
];

export function presetById(id: string): ProviderPreset {
  return PROVIDER_PRESETS.find((preset) => preset.id === id) ?? PROVIDER_PRESETS[PROVIDER_PRESETS.length - 1]!;
}
