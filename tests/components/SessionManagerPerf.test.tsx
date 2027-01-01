import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, renderHook, screen, fireEvent } from "@testing-library/react";
import { describe, expect, it, vi, beforeEach } from "vitest";
import { useSessionSearch } from "@/hooks/useSessionSearch";
import { SessionManagerPage } from "@/components/sessions/SessionManagerPage";
import type { SessionMeta } from "@/types";

vi.mock("@/lib/api/sessions", () => ({
  sessionsApi: {
    list: vi.fn(),
    getMessages: vi.fn().mockResolvedValue([]),
    delete: vi.fn(),
    deleteMany: vi.fn(),
    launchTerminal: vi.fn(),
  },
}));

vi.mock("@/lib/api/pi", () => ({
  piApi: {
    getSessionDiscovery: vi.fn().mockResolvedValue({ status: "ok" }),
  },
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) => {
      if (typeof options?.defaultValue === "string") {
        return options.defaultValue.replace(
          /\{\{(\w+)\}\}/g,
          (_, name) => String(options[name] ?? ""),
        );
      }
      return key;
    },
  }),
}));

import { sessionsApi } from "@/lib/api/sessions";

function makeSession(index: number, overrides: Partial<SessionMeta> = {}): SessionMeta {
  return {
    providerId: index % 2 === 0 ? "codex" : "claude",
    sessionId: `sess-${String(index).padStart(4, "0")}`,
    title: `Session Title ${index}`,
    summary: `Summary for task ${index} with workspace alpha`,
    projectDir: `/workspace/project-${index % 5}`,
    createdAt: 1_700_000_000 + index * 10,
    lastActiveAt: 1_700_000_000 + index * 10,
    sourcePath: `/tmp/sessions/sess-${index}.jsonl`,
    ...overrides,
  };
}

describe("useSessionSearch lazy matching", () => {
  it("sorts by timestamp descending when query is empty and filters by provider", () => {
    const sessions: SessionMeta[] = [
      makeSession(1, { providerId: "codex", lastActiveAt: 100 }),
      makeSession(2, { providerId: "claude", lastActiveAt: 300 }),
      makeSession(3, { providerId: "codex", lastActiveAt: 200 }),
    ];

    const { result, rerender } = renderHook(
      ({ providerFilter }) =>
        useSessionSearch({ sessions, providerFilter }),
      {
        initialProps: { providerFilter: "all" },
      },
    );

    expect(result.current.search("").map((s) => s.sessionId)).toEqual([
      "sess-0002",
      "sess-0003",
      "sess-0001",
    ]);

    rerender({ providerFilter: "codex" });
    expect(result.current.search("").map((s) => s.sessionId)).toEqual([
      "sess-0003",
      "sess-0001",
    ]);
  });

  it("supports case-insensitive multi-token and mid-word matching across metadata fields", () => {
    const sessions: SessionMeta[] = [
      makeSession(1, {
        providerId: "claude",
        sessionId: "abc-9988-xyz",
        title: "Refactor Virtualizer Sidebar",
        summary: "Handles large datasets smoothly",
        projectDir: "/Users/dev/cc-switch",
      }),
      makeSession(2, {
        providerId: "codex",
        sessionId: "def-1122-uvw",
        title: "Pricing Backfill Index",
        summary: "SQLite partial index migration",
        projectDir: "/Users/dev/other-repo",
      }),
    ];

    const { result, rerender } = renderHook(
      ({ providerFilter }) =>
        useSessionSearch({ sessions, providerFilter }),
      {
        initialProps: { providerFilter: "all" },
      },
    );

    expect(result.current.search("virtual switch").map((s) => s.sessionId)).toEqual([
      "abc-9988-xyz",
    ]);

    // Mid-word match on sessionId + uppercase query
    expect(result.current.search("9988 SIDEBAR").map((s) => s.sessionId)).toEqual([
      "abc-9988-xyz",
    ]);

    // Provider filter narrows results without losing search accuracy
    rerender({ providerFilter: "codex" });
    expect(result.current.search("9988 SIDEBAR")).toEqual([]);

    expect(result.current.search("sqlite BACKFILL").map((s) => s.sessionId)).toEqual([
      "def-1122-uvw",
    ]);
  });
});

describe("SessionManagerPage sidebar virtualization", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    window.localStorage.removeItem("cc-switch.sessionManager.listViewMode");
    window.localStorage.removeItem("cc-switch.sessionManager.groupExpansion");
  });

  it("renders a bounded number of virtualized DOM rows for 2,000 sessions in flat view", async () => {
    const manySessions = Array.from({ length: 2000 }, (_, i) =>
      makeSession(i, { providerId: "claude" }),
    );
    vi.mocked(sessionsApi.list).mockResolvedValue(manySessions);

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    const { container } = render(
      <QueryClientProvider client={queryClient}>
        <SessionManagerPage appId="claude" />
      </QueryClientProvider>,
    );

    // Wait for badge showing 2000 sessions
    expect(await screen.findByText("2000")).toBeInTheDocument();

    // Virtualized sidebar should mount only the visible slice + overscan (well under 100 rows)
    const renderedRows = container.querySelectorAll("[data-index]");
    expect(renderedRows.length).toBeGreaterThan(0);
    expect(renderedRows.length).toBeLessThan(80);
  });

  it("renders a bounded number of DOM rows in grouped view when a large provider/directory group is expanded", async () => {
    const manySessions = Array.from({ length: 500 }, (_, i) =>
      makeSession(i, {
        providerId: "codex",
        projectDir: "/workspace/monorepo",
      }),
    );
    vi.mocked(sessionsApi.list).mockResolvedValue(manySessions);
    window.localStorage.setItem(
      "cc-switch.sessionManager.listViewMode",
      "grouped",
    );

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    const { container } = render(
      <QueryClientProvider client={queryClient}>
        <SessionManagerPage appId="codex" />
      </QueryClientProvider>,
    );

    expect((await screen.findAllByText("500")).length).toBeGreaterThan(0);

    // Initially collapsed: only 1 provider header row
    expect(container.querySelectorAll("[data-index]").length).toBe(1);

    // Expand provider group and directory group
    fireEvent.click(
      screen.getByRole("button", { name: /展开或折叠 codex 供应商分组/i }),
    );
    fireEvent.click(
      screen.getByRole("button", { name: /展开或折叠 .*monorepo 目录分组/i }),
    );

    const expandedRows = container.querySelectorAll("[data-index]");
    expect(expandedRows.length).toBeGreaterThan(2);
    expect(expandedRows.length).toBeLessThan(80);
  });
});
