import { enChat } from "./chat";
import { enCommon } from "./common";
import { enErrors } from "./errors";
import { enModels } from "./models";
import { enOnboarding } from "./onboarding";
import { enSettings } from "./settings";
import { enShell } from "./shell";

const merged = {
  ...enCommon,
  ...enErrors,
  ...enChat,
  ...enOnboarding,
  ...enModels,
  ...enSettings,
  ...enShell,
};

export type TKey = keyof typeof merged;
export type Dict = Record<TKey, string>;

export const en: Dict = merged;
