import i18n from "i18next";
import { initReactI18next } from "react-i18next";

import en from "./locales/en.json";
import ja from "./locales/ja.json";
import zh from "./locales/zh.json";
import zhTW from "./locales/zh-TW.json";

type Language = "zh" | "zh-TW" | "en" | "ja";

const DEFAULT_LANGUAGE: Language = "zh";

export const HTML_LANG_MAP: Record<Language, string> = {
  zh: "zh-CN",
  "zh-TW": "zh-TW",
  en: "en",
  ja: "ja",
};

const normalizeLanguage = (language?: string): Language => {
  if (
    language === "zh" ||
    language === "zh-TW" ||
    language === "en" ||
    language === "ja"
  ) {
    return language;
  }

  const lower = language?.toLowerCase();
  if (
    lower?.startsWith("zh-tw") ||
    lower?.startsWith("zh-hk") ||
    lower?.startsWith("zh-mo") ||
    lower?.startsWith("zh-hant")
  ) {
    return "zh-TW";
  }

  if (lower?.startsWith("zh")) {
    return "zh";
  }

  if (lower?.startsWith("ja")) {
    return "ja";
  }

  if (lower?.startsWith("en")) {
    return "en";
  }

  return DEFAULT_LANGUAGE;
};

export const syncDocumentMetadata = (language?: string): void => {
  if (typeof document === "undefined") {
    return;
  }

  const normalizedLanguage = normalizeLanguage(
    language ?? i18n.resolvedLanguage ?? i18n.language,
  );

  if (document.documentElement) {
    document.documentElement.lang = HTML_LANG_MAP[normalizedLanguage];
  }

  const localizedTitle = i18n.t("app.title", {
    lng: normalizedLanguage,
    defaultValue: "CC Switch",
  });
  if (localizedTitle) {
    document.title = localizedTitle;
  }
};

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

const resources = {
  en: {
    translation: en,
  },
  ja: {
    translation: ja,
  },
  zh: {
    translation: zh,
  },
  "zh-TW": {
    translation: zhTW,
  },
};

const initialLanguage = getInitialLanguage();

void i18n.use(initReactI18next).init({
  resources,
  lng: initialLanguage, // 根据本地存储或系统语言选择默认语言
  fallbackLng: "en", // 如果缺少中文翻译则退回英文

  interpolation: {
    escapeValue: false, // React 已经默认转义
  },

  // 开发模式下显示调试信息
  debug: false,
});

syncDocumentMetadata(i18n.resolvedLanguage ?? i18n.language ?? initialLanguage);

i18n.on("languageChanged", (lng) => {
  syncDocumentMetadata(lng);
});

export default i18n;
