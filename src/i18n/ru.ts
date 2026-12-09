import { ruChat } from "./chat";
import { ruCommon } from "./common";
import { ruErrors } from "./errors";
import { ruModels } from "./models";
import { ruOnboarding } from "./onboarding";
import { ruSettings } from "./settings";
import { ruShell } from "./shell";
import type { Dict } from "./en";

export const ru: Dict = {
  ...ruCommon,
  ...ruErrors,
  ...ruChat,
  ...ruOnboarding,
  ...ruModels,
  ...ruSettings,
  ...ruShell,
};
