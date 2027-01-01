import { act, render, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { ReactNode } from "react";
import { useProvidersQuery } from "@/lib/query/queries";
import { ProviderList } from "@/components/providers/ProviderList";
import { ProxyPanel } from "@/components/proxy/ProxyPanel";
import type { Provider } from "@/types";

const invokeMock = vi.fn();
const getAllMock = vi.fn();
const getCurrentMock = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { defaultValue?: string }) =>
      opts?.defaultValue ?? key,
    i18n: { language: "en" },
  }),
}));

vi.mock("@/lib/api/providers", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/api/providers")>();
  return {
    ...actual,
    providersApi: {
      ...actual.providersApi,
      getAll: (...args: unknown[]) => getAllMock(...args),
      getCurrent: (...args: unknown[]) => getCurrentMock(...args),
      getClaudeDesktopStatus: vi.fn().mockResolvedValue(null),
    },
  };
});

vi.mock("@/lib/query/codexOAuth", () => ({
  useCodexOAuthAccounts: () => ({ data: undefined }),
  useCodexOAuthQuota: () => ({ data: undefined, isFetching: false }),
}));

vi.mock("@/lib/query/xaiOAuth", () => ({
  useXaiOAuthQuota: () => ({ data: undefined, isFetching: false }),
}));

vi.mock("@/lib/query/copilot", () => ({
  useCopilotQuota: () => ({ data: undefined, isFetching: false }),
  useCopilotAuth: () => ({ accounts: [] }),
}));

vi.mock("@/hooks/useOpenClaw", () => ({
  useOpenClawLiveProviderIds: () => ({ data: [] }),
  useOpenClawDefaultModel: () => ({ data: null }),
}));

vi.mock("@/hooks/useHermes", () => ({
  useHermesLiveProviderIds: () => ({ data: [] }),
  useHermesModelConfig: () => ({ data: null }),
}));

vi.mock("@/lib/query/omo", () => ({
  useCurrentOmoProviderId: () => ({ data: "" }),
  useCurrentOmoSlimProviderId: () => ({ data: "" }),
}));

vi.mock("@/lib/query/pi", () => ({
  usePiCurrentState: () => ({
    data: undefined,
    isSuccess: false,
    isError: false,
    error: null,
  }),
}));

vi.mock("@/hooks/useStreamCheck", () => ({
  useStreamCheck: () => ({
    checkProvider: vi.fn(),
    isChecking: () => false,
  }),
}));

function makeQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false },
    },
  });
}

function makeWrapper(qc: QueryClient) {
  return ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
}

function makeProvider(id: string, name: string): Provider {
  return {
    id,
    name,
    settingsConfig: {
      env: {
        ANTHROPIC_BASE_URL: `https://${id}.example.com`,
        ANTHROPIC_AUTH_TOKEN: "sk-test",
      },
    },
  };
}

describe("Provider screen performance optimizations", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    getAllMock.mockReset();
    getCurrentMock.mockReset();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("useProvidersQuery runs getAll and getCurrent concurrently and preserves fallback on rejection", async () => {
    let resolveAll!: (val: Record<string, Provider>) => void;
    let resolveCurrent!: (val: string) => void;

    getAllMock.mockImplementation(
      () =>
        new Promise<Record<string, Provider>>((resolve) => {
          resolveAll = resolve;
        }),
    );
    getCurrentMock.mockImplementation(
      () =>
        new Promise<string>((resolve) => {
          resolveCurrent = resolve;
        }),
    );

    const qc = makeQueryClient();
    const { result } = renderHook(() => useProvidersQuery("claude"), {
      wrapper: makeWrapper(qc),
    });

    // Both IPC calls must be initiated before either resolves
    await waitFor(() => {
      expect(getAllMock).toHaveBeenCalledTimes(1);
      expect(getCurrentMock).toHaveBeenCalledTimes(1);
    });

    resolveAll({ p1: makeProvider("p1", "Provider 1") });
    resolveCurrent("p1");

    await waitFor(() => {
      expect(result.current.isSuccess).toBe(true);
    });
    expect(result.current.data?.currentProviderId).toBe("p1");
    expect(Object.keys(result.current.data?.providers ?? {})).toEqual(["p1"]);

    // Verify rejection fallback behavior
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    getAllMock.mockRejectedValueOnce(new Error("all failed"));
    getCurrentMock.mockResolvedValueOnce("p2");

    const qc2 = makeQueryClient();
    const { result: result2 } = renderHook(() => useProvidersQuery("codex"), {
      wrapper: makeWrapper(qc2),
    });

    await waitFor(() => {
      expect(result2.current.isSuccess).toBe(true);
    });
    expect(result2.current.data?.providers).toEqual({});
    expect(result2.current.data?.currentProviderId).toBe("p2");
    errorSpy.mockRestore();
  });

  it("ProviderList batches health polling for 10 queued providers into 1 get_app_provider_health IPC per 5s interval", async () => {
    vi.useFakeTimers();

    const providers: Record<string, Provider> = {};
    const queue = Array.from({ length: 10 }, (_, i) => {
      const id = `p-${i}`;
      providers[id] = makeProvider(id, `Provider ${i}`);
      return {
        providerId: id,
        providerName: `Provider ${i}`,
        appType: "claude",
        queueOrder: i,
      };
    });

    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === "get_auto_failover_enabled") return Promise.resolve(true);
      if (cmd === "get_failover_queue") return Promise.resolve(queue);
      if (cmd === "get_app_provider_health") {
        return Promise.resolve([
          {
            provider_id: "p-0",
            app_type: "claude",
            is_healthy: true,
            consecutive_failures: 0,
            last_success_at: null,
            last_failure_at: null,
            last_error: null,
            updated_at: "2026-01-01T00:00:00Z",
          },
        ]);
      }
      return Promise.resolve(null);
    });

    const qc = makeQueryClient();
    render(
      <QueryClientProvider client={qc}>
        <ProviderList
          providers={providers}
          currentProviderId="p-0"
          appId="claude"
          isProxyRunning={true}
          isProxyTakeover={true}
          onSwitch={vi.fn()}
          onEdit={vi.fn()}
          onDelete={vi.fn()}
          onDuplicate={vi.fn()}
          onOpenWebsite={vi.fn()}
        />
      </QueryClientProvider>,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });

    const singleCalls = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_provider_health",
    );
    const batchCallsInitial = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_app_provider_health",
    );
    expect(singleCalls).toHaveLength(0);
    expect(batchCallsInitial).toHaveLength(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5_000);
    });

    const batchCallsAfter5s = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_app_provider_health",
    );
    expect(batchCallsAfter5s).toHaveLength(2);
    expect(
      invokeMock.mock.calls.filter(([cmd]) => cmd === "get_provider_health"),
    ).toHaveLength(0);
  });

  it("ProxyPanel makes zero failover queue or health IPC calls when proxy is stopped", async () => {
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === "get_proxy_status") {
        return Promise.resolve({
          running: false,
          address: "127.0.0.1",
          port: 15721,
          active_connections: 0,
          total_requests: 0,
          success_requests: 0,
          failed_requests: 0,
          success_rate: 100,
          uptime_seconds: 0,
          current_provider: null,
          current_provider_id: null,
          last_request_at: null,
          last_error: null,
          failover_count: 0,
          active_targets: [],
        });
      }
      if (cmd === "get_proxy_takeover_status") {
        return Promise.resolve({
          claude: false,
          codex: false,
          gemini: false,
          grokbuild: false,
        });
      }
      if (cmd === "get_global_proxy_config") {
        return Promise.resolve({
          proxyEnabled: false,
          listenAddress: "127.0.0.1",
          listenPort: 15721,
          enableLogging: true,
        });
      }
      return Promise.resolve([]);
    });

    const qc = makeQueryClient();
    render(
      <QueryClientProvider client={qc}>
        <ProxyPanel
          enableLocalProxy={false}
          onEnableLocalProxyChange={vi.fn()}
          onToggleProxy={vi.fn().mockResolvedValue(undefined)}
          isProxyPending={false}
        />
      </QueryClientProvider>,
    );

    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith("get_proxy_status");
    });

    const queueCalls = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_failover_queue",
    );
    const healthCalls = invokeMock.mock.calls.filter(
      ([cmd]) =>
        cmd === "get_provider_health" || cmd === "get_app_provider_health",
    );
    expect(queueCalls).toHaveLength(0);
    expect(healthCalls).toHaveLength(0);
  });
});
