import { afterEach, describe, expect, it } from "vitest";
import i18n, {
  HTML_LANG_MAP,
  resolveHtmlLang,
  syncDocumentMetadata,
} from "@/i18n";

describe("i18n document metadata synchronization", () => {
  afterEach(async () => {
    await i18n.changeLanguage("zh");
  });

  it("maps supported locales to canonical BCP 47 html lang tags", () => {
    expect(HTML_LANG_MAP).toEqual({
      zh: "zh-CN",
      "zh-TW": "zh-TW",
      en: "en",
      ja: "ja",
    });

    expect(resolveHtmlLang("zh")).toBe("zh-CN");
    expect(resolveHtmlLang("zh-CN")).toBe("zh-CN");
    expect(resolveHtmlLang("zh-TW")).toBe("zh-TW");
    expect(resolveHtmlLang("en")).toBe("en");
    expect(resolveHtmlLang("en-US")).toBe("en");
    expect(resolveHtmlLang("ja")).toBe("ja");
    expect(resolveHtmlLang("ja-JP")).toBe("ja");
    expect(resolveHtmlLang(undefined)).toBe("zh-CN");
  });

  it("updates documentElement.lang and document.title when language changes", async () => {
    await i18n.changeLanguage("en");
    expect(document.documentElement.lang).toBe("en");
    expect(document.title).toBe("CC Switch");

    await i18n.changeLanguage("ja");
    expect(document.documentElement.lang).toBe("ja");
    expect(document.title).toBe("CC Switch");

    await i18n.changeLanguage("zh-TW");
    expect(document.documentElement.lang).toBe("zh-TW");
    expect(document.title).toBe("CC Switch");

    syncDocumentMetadata("zh");
    expect(document.documentElement.lang).toBe("zh-CN");
  });

  it("formats document.title as '<View Title> - <App Title>' and handles edge cases", async () => {
    await i18n.changeLanguage("en");

    syncDocumentMetadata("en", "Settings");
    expect(document.title).toBe("Settings - CC Switch");

    syncDocumentMetadata("en", "   ");
    expect(document.title).toBe("CC Switch");

    syncDocumentMetadata("en", "CC Switch");
    expect(document.title).toBe("CC Switch");

    await i18n.changeLanguage("ja");
    syncDocumentMetadata("ja", "設定");
    expect(document.documentElement.lang).toBe("ja");
    expect(document.title).toBe("設定 - CC Switch");
  });
});
