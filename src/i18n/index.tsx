import { createContext, useCallback, useContext, useMemo } from "react";
import type { ReactNode } from "react";
import { en } from "./en";
import type { Dict, TKey } from "./en";
import { ru } from "./ru";

export type Locale = "en" | "ru";
export type { TKey };
export type Vars = Record<string, string | number>;

const DICTS: Record<Locale, Dict> = { en, ru };

let activeLocale: Locale = "en";

export function getActiveLocale(): Locale {
  return activeLocale;
}

export function setActiveLocale(locale: Locale) {
  activeLocale = locale;
  if (typeof document !== "undefined") {
    document.documentElement.lang = locale;
  }
}

/** OS/WebView locale, used until the user picks a language explicitly. */
export function detectLocale(): Locale {
  if (typeof navigator === "undefined") return "en";
  const candidates =
    navigator.languages && navigator.languages.length > 0
      ? navigator.languages
      : [navigator.language];
  for (const candidate of candidates) {
    if (candidate) return candidate.toLowerCase().startsWith("ru") ? "ru" : "en";
  }
  return "en";
}

export function resolveLocale(language: string | null | undefined): Locale {
  if (language === "en" || language === "ru") return language;
  return detectLocale();
}

function interpolate(template: string, vars?: Vars): string {
  if (!vars) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in vars ? String(vars[name]) : match,
  );
}

export function translate(locale: Locale, key: TKey, vars?: Vars): string {
  return interpolate(DICTS[locale][key] ?? en[key], vars);
}

/** Translation for non-React modules (error mappers, formatters). */
export function tr(key: TKey, vars?: Vars): string {
  return translate(activeLocale, key, vars);
}

const I18nContext = createContext<{ locale: Locale }>({ locale: "en" });

export function I18nProvider({
  locale,
  children,
}: {
  locale: Locale;
  children: ReactNode;
}) {
  // Keep the module-level locale in sync before children render, so
  // non-React helpers such as formatters resolve the right dictionary.
  setActiveLocale(locale);
  const value = useMemo(() => ({ locale }), [locale]);
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): { locale: Locale } {
  return useContext(I18nContext);
}

export function useT() {
  const { locale } = useI18n();
  return useCallback(
    (key: TKey, vars?: Vars) => translate(locale, key, vars),
    [locale],
  );
}
