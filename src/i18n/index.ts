import i18n from "i18next";
import { initReactI18next } from "react-i18next";

import en from "./locales/en.json";

export type Language = "zh" | "zh-TW" | "en" | "ja";

const DEFAULT_LANGUAGE: Language = "zh";

const localeLoaders: Record<
  Exclude<Language, "en">,
  () => Promise<{ default: Record<string, unknown> }>
> = {
  zh: () => import("./locales/zh.json"),
  "zh-TW": () => import("./locales/zh-TW.json"),
  ja: () => import("./locales/ja.json"),
};

const inFlightLocaleLoads = new Map<string, Promise<void>>();

function normalizeLocaleKey(language?: string): Language {
  if (!language) return DEFAULT_LANGUAGE;
  if (
    language === "zh" ||
    language === "zh-TW" ||
    language === "en" ||
    language === "ja"
  ) {
    return language;
  }
  const normalized = language.toLowerCase().replace(/_/g, "-");
  if (
    normalized.startsWith("zh-tw") ||
    normalized.startsWith("zh-hk") ||
    normalized.startsWith("zh-mo") ||
    normalized.startsWith("zh-hant")
  ) {
    return "zh-TW";
  }
  if (normalized.startsWith("zh")) return "zh";
  if (normalized.startsWith("ja")) return "ja";
  if (normalized.startsWith("en")) return "en";
  return DEFAULT_LANGUAGE;
}

export function isLocaleLoaded(language: string): boolean {
  const normalized = normalizeLocaleKey(language);
  return (
    normalized === "en" || i18n.hasResourceBundle(normalized, "translation")
  );
}

export async function ensureLocaleLoaded(language: string): Promise<void> {
  const normalized = normalizeLocaleKey(language);
  if (
    normalized === "en" ||
    i18n.hasResourceBundle(normalized, "translation")
  ) {
    return;
  }

  const existing = inFlightLocaleLoads.get(normalized);
  if (existing) {
    return existing;
  }

  const loader = localeLoaders[normalized];
  const loadPromise = loader()
    .then((mod) => {
      i18n.addResourceBundle(
        normalized,
        "translation",
        mod.default,
        true,
        true,
      );
    })
    .finally(() => {
      inFlightLocaleLoads.delete(normalized);
    });

  inFlightLocaleLoads.set(normalized, loadPromise);
  return loadPromise;
}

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

export function syncDocumentMetadata(language?: string): void {
  if (typeof document === "undefined") return;
  const activeLanguage = language || i18n.resolvedLanguage || i18n.language;
  document.documentElement.lang = resolveHtmlLang(activeLanguage);
  const title = i18n.t("app.title", {
    lng: activeLanguage,
    defaultValue: "CC Switch",
  });
  if (title) {
    document.title = title;
  }
}

const getInitialLanguage = (): Language => {
  if (typeof window !== "undefined") {
    try {
      const stored = window.localStorage.getItem("language");
      if (
        stored === "zh" ||
        stored === "zh-TW" ||
        stored === "en" ||
        stored === "ja"
      ) {
        return stored;
      }
    } catch (error) {
      console.warn("[i18n] Failed to read stored language preference", error);
    }
  }

  const navigatorLang =
    typeof navigator !== "undefined"
      ? (navigator.language?.toLowerCase() ??
        navigator.languages?.[0]?.toLowerCase())
      : undefined;

  if (navigatorLang === "zh") {
    return "zh";
  }

  if (
    navigatorLang?.startsWith("zh-tw") ||
    navigatorLang?.startsWith("zh-hk") ||
    navigatorLang?.startsWith("zh-mo") ||
    navigatorLang?.startsWith("zh-hant")
  ) {
    return "zh-TW";
  }

  if (navigatorLang?.startsWith("zh")) {
    return "zh";
  }

  if (navigatorLang?.startsWith("ja")) {
    return "ja";
  }

  if (navigatorLang?.startsWith("en")) {
    return "en";
  }

  return DEFAULT_LANGUAGE;
};

const initialLanguage = getInitialLanguage();

const resources = {
  en: {
    translation: en,
  },
};

i18n.use(initReactI18next).init({
  resources,
  lng: initialLanguage, // 根据本地存储或系统语言选择默认语言
  fallbackLng: "en", // 如果缺少中文翻译则退回英文

  interpolation: {
    escapeValue: false, // React 已经默认转义
  },

  // 开发模式下显示调试信息
  debug: false,
});

const originalChangeLanguage = i18n.changeLanguage.bind(i18n);
i18n.changeLanguage = ((
  lng?: string,
  callback?: Parameters<typeof i18n.changeLanguage>[1],
) => {
  if (!lng || isLocaleLoaded(lng)) {
    return originalChangeLanguage(lng, callback);
  }
  return ensureLocaleLoaded(lng).then(() =>
    originalChangeLanguage(lng, callback),
  );
}) as typeof i18n.changeLanguage;

export const i18nReady: Promise<void> = (async () => {
  try {
    await ensureLocaleLoaded(initialLanguage);
  } catch (error) {
    // English is bundled. A missing lazy chunk must not block bootstrap
    // or overwrite the user's preferred language for the next launch.
    console.warn("[i18n] Failed to load the startup locale", error);
    await originalChangeLanguage("en");
  }
  syncDocumentMetadata(i18n.resolvedLanguage || i18n.language);
})();

syncDocumentMetadata(i18n.resolvedLanguage || i18n.language);
i18n.on("languageChanged", (lng) => {
  syncDocumentMetadata(lng);
});

export default i18n;
