import { expect, it, vi } from "vitest";

it("boots in English when the saved locale chunk cannot be loaded", async () => {
  const previous = window.localStorage.getItem("language");
  window.localStorage.setItem("language", "ja");
  vi.doMock("@/i18n/locales/ja.json", () => {
    throw new Error("unavailable locale");
  });
  try {
    const { default: i18n, i18nReady } = await import("@/i18n");
    await expect(i18nReady).resolves.toBeUndefined();
    expect(i18n.resolvedLanguage).toBe("en");
    expect(document.documentElement.lang).toBe("en");
    expect(i18n.t("app.title")).toBe("CC Switch");
    expect(window.localStorage.getItem("language")).toBe("ja");
  } finally {
    vi.doUnmock("@/i18n/locales/ja.json");
    if (previous === null) window.localStorage.removeItem("language");
    else window.localStorage.setItem("language", previous);
  }
});
