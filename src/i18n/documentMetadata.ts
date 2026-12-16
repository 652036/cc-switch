import i18n from "i18next";

export type Language = "zh" | "zh-TW" | "en" | "ja";

export const DEFAULT_LANGUAGE: Language = "zh";

export const HTML_LANG_MAP: Record<Language, string> = {
  zh: "zh-CN",
  "zh-TW": "zh-TW",
  en: "en",
  ja: "ja",
};

export function resolveHtmlLang(language?: string): string {
  if (!language) return HTML_LANG_MAP[DEFAULT_LANGUAGE];
  if (language in HTML_LANG_MAP) {
    return HTML_LANG_MAP[language as Language];
  }
  const normalized = language.toLowerCase();
  if (
    normalized.startsWith("zh-tw") ||
    normalized.startsWith("zh-hk") ||
    normalized.startsWith("zh-mo") ||
    normalized.startsWith("zh-hant")
  ) {
    return HTML_LANG_MAP["zh-TW"];
  }
  if (normalized.startsWith("zh")) return HTML_LANG_MAP.zh;
  if (normalized.startsWith("ja")) return HTML_LANG_MAP.ja;
  if (normalized.startsWith("en")) return HTML_LANG_MAP.en;
  return HTML_LANG_MAP[DEFAULT_LANGUAGE];
}

export function syncDocumentMetadata(
  language?: string,
  pageTitle?: string,
): void {
  if (typeof document === "undefined") return;
  const activeLanguage = language || i18n.resolvedLanguage || i18n.language;
  document.documentElement.lang = resolveHtmlLang(activeLanguage);
  const appTitle = i18n.isInitialized
    ? i18n.t("app.title", {
        lng: activeLanguage,
        defaultValue: "CC Switch",
      })
    : "CC Switch";
  const trimmedPageTitle = pageTitle?.trim();
  if (trimmedPageTitle && appTitle && trimmedPageTitle !== appTitle) {
    document.title = `${trimmedPageTitle} - ${appTitle}`;
  } else if (appTitle) {
    document.title = appTitle;
  }
}
