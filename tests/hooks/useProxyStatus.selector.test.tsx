import { Profiler } from "react";
import { render, act } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { useProxyStatus } from "@/hooks/useProxyStatus";
import type { ProxyStatus } from "@/types/proxy";

const getProxyStatusMock = vi.fn<() => Promise<ProxyStatus>>();
const getProxyTakeoverStatusMock = vi.fn();

vi.mock("@/lib/api/proxy", () => ({
  proxyApi: {
    getProxyStatus: () => getProxyStatusMock(),
    getProxyTakeoverStatus: () => getProxyTakeoverStatusMock(),
    startProxyServer: vi.fn(),
    stopProxyServer: vi.fn(),
    stopProxyWithRestore: vi.fn(),
    setProxyTakeoverForApp: vi.fn(),
  },
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { defaultValue?: string }) =>
      opts?.defaultValue ?? key,
  }),
}));

function makeStatus(overrides: Partial<ProxyStatus> = {}): ProxyStatus {
  return {
    running: true,
    address: "127.0.0.1",
    port: 15721,
    active_connections: 0,
    total_requests: 10,
    success_requests: 10,
    failed_requests: 0,
    success_rate: 100,
    uptime_seconds: 10,
    current_provider: "Provider A",
    current_provider_id: "p-a",
    last_request_at: null,
    last_error: null,
    failover_count: 0,
    active_targets: [
      { app_type: "claude", provider_name: "Claude A", provider_id: "c-a" },
      { app_type: "codex", provider_name: "Codex A", provider_id: "x-a" },
    ],
    ...overrides,
  };
}

function ProxyStatusConsumer() {
  const { status, isRunning } = useProxyStatus();
  return (
    <div data-testid="proxy-consumer">
      {isRunning ? `${status?.address}:${status?.port}` : "stopped"}
      {status?.active_targets
        ?.map((t) => `${t.app_type}:${t.provider_id}`)
        .join(",")}
    </div>
  );
}

describe("useProxyStatus coarse selector stability", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    getProxyStatusMock.mockReset();
    getProxyTakeoverStatusMock.mockReset();
    getProxyTakeoverStatusMock.mockResolvedValue({
      claude: true,
      codex: false,
      gemini: false,
      grokbuild: false,
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("causes 0 extra commits across repeated 2s polls when only uptime_seconds and counters change", async () => {
    let tick = 0;
    getProxyStatusMock.mockImplementation(() => {
      tick += 1;
      return Promise.resolve(
        makeStatus({
          uptime_seconds: tick * 2,
          total_requests: 10 + tick,
          success_requests: 10 + tick,
          active_connections: tick % 3,
          failover_count: tick,
        }),
      );
    });

    const qc = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    let commits = 0;
    const onRender = () => {
      commits += 1;
    };

    render(
      <QueryClientProvider client={qc}>
        <Profiler id="proxy-consumer" onRender={onRender}>
          <ProxyStatusConsumer />
        </Profiler>
      </QueryClientProvider>,
    );

    // Flush initial queries
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    const commitsAfterMount = commits;
    expect(getProxyStatusMock).toHaveBeenCalledTimes(1);

    // Advance 10 seconds (5 polls at 2000ms each) with changing uptime & counters
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10_000);
    });

    expect(getProxyStatusMock.mock.calls.length).toBeGreaterThanOrEqual(5);
    expect(commits - commitsAfterMount).toBe(0);
  });

  it("does not re-render when active_targets arrive in different array orders, but commits immediately on coarse change", async () => {
    let poll = 0;
    getProxyStatusMock.mockImplementation(() => {
      poll += 1;
      if (poll === 1) {
        return Promise.resolve(
          makeStatus({
            uptime_seconds: 2,
            active_targets: [
              { app_type: "codex", provider_name: "Codex A", provider_id: "x-a" },
              { app_type: "claude", provider_name: "Claude A", provider_id: "c-a" },
            ],
          }),
        );
      }
      if (poll === 2) {
        // Reversed order of identical active_targets + bumped uptime
        return Promise.resolve(
          makeStatus({
            uptime_seconds: 4,
            active_targets: [
              { app_type: "claude", provider_name: "Claude A", provider_id: "c-a" },
              { app_type: "codex", provider_name: "Codex A", provider_id: "x-a" },
            ],
          }),
        );
      }
      // Poll 3: actual active target provider changed
      return Promise.resolve(
        makeStatus({
          uptime_seconds: 6,
          active_targets: [
            { app_type: "claude", provider_name: "Claude B", provider_id: "c-b" },
            { app_type: "codex", provider_name: "Codex A", provider_id: "x-a" },
          ],
        }),
      );
    });

    const qc = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    let commits = 0;
    const { getByTestId } = render(
      <QueryClientProvider client={qc}>
        <Profiler id="order-test" onRender={() => { commits += 1; }}>
          <ProxyStatusConsumer />
        </Profiler>
      </QueryClientProvider>,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    const commitsAfterPoll1 = commits;
    expect(getByTestId("proxy-consumer").textContent).toContain("claude:c-a,codex:x-a");

    // Poll 2: reversed active_targets order -> 0 commits
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000);
    });
    expect(getProxyStatusMock).toHaveBeenCalledTimes(2);
    expect(commits - commitsAfterPoll1).toBe(0);

    // Poll 3: target changed -> commits immediately
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2_000);
    });
    expect(getProxyStatusMock).toHaveBeenCalledTimes(3);
    expect(commits - commitsAfterPoll1).toBeGreaterThanOrEqual(1);
    expect(getByTestId("proxy-consumer").textContent).toContain("claude:c-b,codex:x-a");
  });
});
