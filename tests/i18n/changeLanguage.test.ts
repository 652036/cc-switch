import i18next from "i18next";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function createDeferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("i18n.changeLanguage race and rejection handling", () => {
  beforeEach(() => {
    vi.resetModules();
    // The external i18next singleton survives resetModules. Each bootstrap
    // installs a changeLanguage wrapper, so give it a fresh real instance.
    const instance = i18next.createInstance();
    vi.doMock("i18next", () => ({ default: instance }));
    window.localStorage.setItem("language", "en");
  });

  afterEach(() => {
    vi.doUnmock("i18next");
    vi.doUnmock("@/i18n/locales/zh.json");
    vi.doUnmock("@/i18n/locales/ja.json");
    window.localStorage.removeItem("language");
  });

  it("resolves the saved language after loading its startup bundle", async () => {
    window.localStorage.setItem("language", "zh");
    vi.doMock("@/i18n/locales/zh.json", () => ({
      default: { app: { title: "CC Switch ZH" } },
    }));

    const { default: i18n, i18nReady } = await import("@/i18n");
    await i18nReady;

    expect(i18n.resolvedLanguage).toBe("zh");
    expect(document.documentElement.lang).toBe("zh-CN");
    expect(document.title).toBe("CC Switch ZH");
  });

  it.each(["success", "failure"])(
    "preserves a newer choice after startup locale %s",
    async (outcome) => {
      window.localStorage.setItem("language", "zh");
      const zh = createDeferred<{ default: Record<string, unknown> }>();
      const started = createDeferred<void>();
      const loadZh = vi.fn(() => {
        started.resolve();
        return zh.promise;
      });
      vi.doMock("@/i18n/locales/zh.json", loadZh);
      vi.doMock("@/i18n/locales/ja.json", () => ({
        default: { app: { title: "CC Switch JA" } },
      }));

      const { default: i18n, i18nReady } = await import("@/i18n");
      await started.promise;
      await i18n.changeLanguage("ja");
      expect(i18n.resolvedLanguage).toBe("ja");
      if (outcome === "success") {
        zh.resolve({ default: { app: { title: "CC Switch ZH" } } });
      } else {
        zh.reject(new Error("startup locale unavailable"));
      }
      await i18nReady;

      expect(loadZh).toHaveBeenCalledOnce();
      expect(i18n.hasResourceBundle("zh", "translation")).toBe(
        outcome === "success",
      );
      expect(i18n.resolvedLanguage).toBe("ja");
      expect(document.documentElement.lang).toBe("ja");
      expect(document.title).toBe("CC Switch JA");
    },
  );

  it("ignores stale out-of-order locale loads during rapid zh -> ja switching", async () => {
    const zhDeferred = createDeferred<{ default: Record<string, unknown> }>();
    const jaDeferred = createDeferred<{ default: Record<string, unknown> }>();

    vi.doMock("@/i18n/locales/zh.json", () => zhDeferred.promise);
    vi.doMock("@/i18n/locales/ja.json", () => jaDeferred.promise);

    const { default: i18n, i18nReady } = await import("@/i18n");
    await i18nReady;

    const zhCallback = vi.fn();
    const jaCallback = vi.fn();

    const zhPromise = i18n.changeLanguage("zh", zhCallback);
    const jaPromise = i18n.changeLanguage("ja", jaCallback);

    // Resolve ja first, then resolve zh out of order.
    jaDeferred.resolve({ default: { app: { title: "CC Switch JA" } } });
    await jaPromise;
    expect(i18n.language).toBe("ja");
    expect(jaCallback).toHaveBeenCalledTimes(1);

    zhDeferred.resolve({ default: { app: { title: "CC Switch ZH" } } });
    await zhPromise;

    // Language must remain "ja" and must not revert to "zh".
    expect(i18n.language).toBe("ja");
    expect(zhCallback).toHaveBeenCalledTimes(1);
    expect(zhCallback.mock.calls[0]?.[0]).toBeUndefined();
  });

  it("ignores stale locale load when user switches back to already-loaded en", async () => {
    const zhDeferred = createDeferred<{ default: Record<string, unknown> }>();
    vi.doMock("@/i18n/locales/zh.json", () => zhDeferred.promise);

    const { default: i18n, i18nReady } = await import("@/i18n");
    await i18nReady;

    const zhPromise = i18n.changeLanguage("zh");
    await i18n.changeLanguage("en");
    expect(i18n.language).toBe("en");

    zhDeferred.resolve({ default: { app: { title: "CC Switch ZH" } } });
    await zhPromise;

    expect(i18n.language).toBe("en");
  });

  it("invokes callback and rejects when ensureLocaleLoaded fails", async () => {
    vi.doMock("@/i18n/locales/ja.json", () =>
      Promise.reject(new Error("chunk load failed")),
    );

    const { default: i18n, i18nReady } = await import("@/i18n");
    await i18nReady;

    const callback = vi.fn();
    let caughtError: unknown;
    try {
      await i18n.changeLanguage("ja", callback);
    } catch (error) {
      caughtError = error;
    }

    expect(caughtError).toBeInstanceOf(Error);
    expect(callback).toHaveBeenCalledTimes(1);
    expect(callback.mock.calls[0]?.[0]).toBe(caughtError);
    expect(i18n.language).toBe("en");
  });
});
