import { render, screen, act } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { ProviderCard } from "@/components/providers/ProviderCard";
import type { Provider } from "@/types";

const invokeMock = vi.fn();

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

vi.mock("@/lib/query/queries", () => ({
  useUsageQuery: () => ({
    data: null,
    isFetching: false,
    refetch: vi.fn(),
  }),
}));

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

function makeProvider(overrides: Partial<Provider> = {}): Provider {
  return {
    id: "p-1",
    name: "Custom Provider",
    settingsConfig: {
      env: {
        ANTHROPIC_BASE_URL: "https://api.example.com",
        ANTHROPIC_AUTH_TOKEN: "sk-test",
      },
    },
    ...overrides,
  };
}

function makeQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false },
    },
  });
}

function makeCardProps(overrides: Partial<Parameters<typeof ProviderCard>[0]> = {}) {
  return {
    provider: makeProvider(),
    isCurrent: false,
    appId: "claude" as const,
    onSwitch: vi.fn(),
    onEdit: vi.fn(),
    onDelete: vi.fn(),
    onDuplicate: vi.fn(),
    onConfigureUsage: vi.fn(),
    onOpenWebsite: vi.fn(),
    isProxyRunning: false,
    isInFailoverQueue: false,
    ...overrides,
  };
}

describe("ProviderCard health polling gating", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    invokeMock.mockReset();
    invokeMock.mockImplementation((cmd: string) => {
      if (cmd === "get_provider_health") {
        return Promise.resolve({
          provider_id: "p-1",
          app_type: "claude",
          is_healthy: true,
          consecutive_failures: 0,
          last_success_at: null,
          last_failure_at: null,
          last_error: null,
          updated_at: "1970-01-01T00:00:00Z",
        });
      }
      return Promise.resolve(null);
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("makes zero get_provider_health IPC calls over 15s when proxy is stopped (10 mounted cards)", async () => {
    const qc = makeQueryClient();
    const providers = Array.from({ length: 10 }, (_, i) =>
      makeProvider({ id: `p-${i}`, name: `Provider ${i}` }),
    );

    render(
      <QueryClientProvider client={qc}>
        {providers.map((provider) => (
          <ProviderCard
            key={provider.id}
            {...makeCardProps({
              provider,
              isProxyRunning: false,
              isInFailoverQueue: true,
            })}
          />
        ))}
      </QueryClientProvider>,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });

    const healthCalls = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_provider_health",
    );
    expect(healthCalls).toHaveLength(0);
  });

  it("makes zero get_provider_health IPC calls over 15s when card is not in failover queue", async () => {
    const qc = makeQueryClient();
    render(
      <QueryClientProvider client={qc}>
        <ProviderCard
          {...makeCardProps({
            isProxyRunning: true,
            isInFailoverQueue: false,
          })}
        />
      </QueryClientProvider>,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });

    const healthCalls = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_provider_health",
    );
    expect(healthCalls).toHaveLength(0);
  });

  it("makes zero get_provider_health IPC calls over 15s when supportsOfficialRouting is true", async () => {
    const qc = makeQueryClient();
    // Codex official managed account supports official proxy routing
    const officialCodex = makeProvider({
      id: "codex-official",
      name: "OpenAI Official",
      category: "official",
      meta: { providerType: "codex_oauth" },
      settingsConfig: {},
    });

    render(
      <QueryClientProvider client={qc}>
        <ProviderCard
          {...makeCardProps({
            appId: "codex",
            provider: officialCodex,
            isProxyRunning: true,
            isInFailoverQueue: true,
          })}
        />
      </QueryClientProvider>,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });

    const healthCalls = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_provider_health",
    );
    expect(healthCalls).toHaveLength(0);
  });

  it("polls get_provider_health and renders ProviderHealthBadge when all four conditions hold", async () => {
    const qc = makeQueryClient();
    render(
      <QueryClientProvider client={qc}>
        <ProviderCard
          {...makeCardProps({
            isProxyRunning: true,
            isInFailoverQueue: true,
          })}
        />
      </QueryClientProvider>,
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });

    const healthCalls = invokeMock.mock.calls.filter(
      ([cmd]) => cmd === "get_provider_health",
    );
    expect(healthCalls.length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("正常")).toBeInTheDocument();
  });
});
