import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import en from "@/i18n/locales/en.json";
import ja from "@/i18n/locales/ja.json";
import zh from "@/i18n/locales/zh.json";
import zhTW from "@/i18n/locales/zh-TW.json";

const LOCALE_EXPECTATIONS = [
  { locale: "zh", htmlLang: "zh-CN", title: zh.app.title },
  { locale: "zh-TW", htmlLang: "zh-TW", title: zhTW.app.title },
  { locale: "en", htmlLang: "en", title: en.app.title },
  { locale: "ja", htmlLang: "ja", title: ja.app.title },
] as const;

describe("i18n document metadata synchronization", () => {
  beforeEach(() => {
    vi.resetModules();
    localStorage.clear();
    document.documentElement.lang = "";
    document.title = "";
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it.each(LOCALE_EXPECTATIONS)(
    "syncs document lang and title on initial load when localStorage.language is $locale",
    async ({ locale, htmlLang, title }) => {
      localStorage.setItem("language", locale);

      await import("@/i18n");

      expect(document.documentElement.lang).toBe(htmlLang);
      expect(document.title).toBe(title);
    },
  );

  it("updates document lang and title immediately on i18n.changeLanguage for all locales", async () => {
    localStorage.setItem("language", "zh");
    const { default: i18n } = await import("@/i18n");

    for (const { locale, htmlLang, title } of LOCALE_EXPECTATIONS) {
      await i18n.changeLanguage(locale);
      expect(document.documentElement.lang).toBe(htmlLang);
      expect(document.title).toBe(title);
    }
  });

  it("does not throw when document is undefined", async () => {
    const { syncDocumentMetadata } = await import("@/i18n");

    vi.stubGlobal("document", undefined);
    expect(() => syncDocumentMetadata("en")).not.toThrow();
  });

  it("defines skip link and providers page heading translations in all four locales", () => {
    for (const bundle of [en, zh, zhTW, ja]) {
      expect(bundle.common.skipToMainContent).toBeTruthy();
      expect(bundle.provider.pageHeading).toContain("{{appName}}");
    }
  });
});
