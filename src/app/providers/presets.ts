import type { ComponentType } from "react";
import {
  Anthropic,
  DeepSeek,
  Gemini,
  Groq,
  OpenAI,
  OpenRouter,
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
    id: "openrouter",
    name: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    protocol: "openai",
    icon: OpenRouter,
  },
  {
    id: "gemini",
    name: "Google Gemini",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    protocol: "openai",
    icon: Gemini,
  },
  {
    id: "groq",
    name: "Groq",
    baseUrl: "https://api.groq.com/openai/v1",
    protocol: "openai",
    icon: Groq,
  },
  {
    id: "deepseek",
    name: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    protocol: "openai",
    icon: DeepSeek,
  },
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
    baseUrl: "https://api.anthropic.com",
    protocol: "anthropic",
    icon: Anthropic,
  },
  {
    id: "opencode-zen",
    name: "OpenCode Zen",
    baseUrl: "https://opencode.ai/zen/v1",
    protocol: "openai",
    icon: SquareCode,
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
