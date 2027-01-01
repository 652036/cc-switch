import { act, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { describe, expect, it, vi, afterEach } from "vitest";
import i18next from "i18next";
import { toast } from "sonner";
import { DeepLinkListener } from "@/components/DeepLinkListener";
import { emitTauriEvent } from "../msw/tauriMocks";

vi.mock("@/components/ui/dialog", () => ({
  Dialog: ({
    open,
    children,
  }: {
    open?: boolean;
    children: React.ReactNode;
  }) => (open ? <div data-testid="deeplink-dialog-open">{children}</div> : null),
  DialogContent: ({ children }: { children: React.ReactNode }) => (
    <div>{children}</div>
  ),
  DialogHeader: ({ children }: { children: React.ReactNode }) => (
    <div>{children}</div>
  ),
  DialogTitle: ({ children }: { children: React.ReactNode }) => (
    <h1>{children}</h1>
  ),
  DialogDescription: ({ children }: { children: React.ReactNode }) => (
    <p>{children}</p>
  ),
  DialogFooter: ({ children }: { children: React.ReactNode }) => (
    <div>{children}</div>
  ),
}));

describe("Entry bundle lazy loading (DeepLinkListener & lazy en locale)", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.doUnmock("i18next");
    vi.doUnmock("@/i18n/locales/en.json");
    vi.doUnmock("@/i18n/locales/zh.json");
    window.localStorage.removeItem("language");
  });

  it("handles deeplink-error via toast and lazily mounts DeepLinkImportDialog on first deeplink-import with payload intact", async () => {
    const toastErrorSpy = vi.spyOn(toast, "error").mockImplementation(() => "");
    const queryClient = new QueryClient();

    render(
      <QueryClientProvider client={queryClient}>
        <DeepLinkListener />
      </QueryClientProvider>,
    );

    expect(screen.queryByTestId("deeplink-dialog-open")).not.toBeInTheDocument();

    // Error event shows toast without mounting dialog
    await act(async () => {
      emitTauriEvent("deeplink-error", {
        url: "ccswitch://invalid",
        error: "Malformed link",
      });
    });

    expect(toastErrorSpy).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("deeplink-dialog-open")).not.toBeInTheDocument();

    // First deeplink-import lazily loads DeepLinkImportDialog and forwards payload
    await act(async () => {
      emitTauriEvent("deeplink-import", {
        version: "v1",
        resource: "prompt",
        app: "claude",
        name: "Lazy Loaded Prompt",
        content: btoa("Hello from lazy deep link"),
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId("deeplink-dialog-open")).toBeInTheDocument();
      expect(screen.getByText("Lazy Loaded Prompt")).toBeInTheDocument();
    });
  });

  it("does not eagerly load en.json on non-English startup and loads en.json on demand", async () => {
    vi.resetModules();
    const instance = i18next.createInstance();
    vi.doMock("i18next", () => ({ default: instance }));
    window.localStorage.setItem("language", "zh");

    const loadEn = vi.fn(() => ({
      default: { app: { title: "CC Switch EN" } },
    }));
    const loadZh = vi.fn(() => ({
      default: { app: { title: "CC Switch ZH" } },
    }));
    vi.doMock("@/i18n/locales/en.json", loadEn);
    vi.doMock("@/i18n/locales/zh.json", loadZh);

    const { default: i18n, i18nReady, isLocaleLoaded } = await import("@/i18n");
    await i18nReady;

    expect(loadZh).toHaveBeenCalledOnce();
    expect(loadEn).not.toHaveBeenCalled();
    expect(isLocaleLoaded("zh")).toBe(true);
    expect(isLocaleLoaded("en")).toBe(false);

    // Switching to English loads en.json on demand
    await i18n.changeLanguage("en");
    expect(loadEn).toHaveBeenCalledOnce();
    expect(isLocaleLoaded("en")).toBe(true);
    expect(i18n.resolvedLanguage).toBe("en");
  });
});
