import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Search } from "lucide-react";
import { describe, expect, it, vi } from "vitest";
import PromptListItem from "@/components/prompts/PromptListItem";
import PromptToggle from "@/components/prompts/PromptToggle";
import { ProviderActions } from "@/components/providers/ProviderActions";
import { ProviderCard } from "@/components/providers/ProviderCard";
import { SessionManagerPage } from "@/components/sessions/SessionManagerPage";
import { BackupListSection } from "@/components/settings/BackupListSection";
import { LogConfigPanel } from "@/components/settings/LogConfigPanel";
import { TerminalSettings } from "@/components/settings/TerminalSettings";
import { WebdavSyncSection } from "@/components/settings/WebdavSyncSection";
import { Button, IconButton } from "@/components/ui/button";
import JsonEditor from "@/components/JsonEditor";
import { GlobalProxySettings } from "@/components/settings/GlobalProxySettings";
import { RectifierConfigPanel } from "@/components/settings/RectifierConfigPanel";
import McpWizardModal from "@/components/mcp/McpWizardModal";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { settingsApi } from "@/lib/api/settings";
import { setSessionFixtures } from "../msw/state";

vi.mock("@/components/sessions/SessionToc", () => ({
  SessionTocSidebar: () => null,
  SessionTocDialog: () => null,
}));

vi.mock("@/hooks/useBackupManager", () => ({
  useBackupManager: () => ({
    backups: [],
    isLoading: false,
    createBackup: vi.fn(),
    restoreBackup: vi.fn(),
    deleteBackup: vi.fn(),
    renameBackup: vi.fn(),
    isCreating: false,
    isRestoring: false,
    isDeleting: false,
    isRenaming: false,
  }),
}));

vi.mock("@/lib/query/queries", async () => {
  const actual = await vi.importActual<typeof import("@/lib/query/queries")>(
    "@/lib/query/queries",
  );
  return {
    ...actual,
    useUsageQuery: () => ({
      data: {
        success: true,
        data: [
          {
            planName: "Plan A",
            remaining: 50,
            unit: "USD",
            isValid: true,
          },
          {
            planName: "Plan B",
            remaining: 25,
            unit: "USD",
            isValid: true,
          },
        ],
      },
      isLoading: false,
      refetch: vi.fn(),
    }),
  };
});

function withQueryClient(ui: React.ReactElement) {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });
  return (
    <QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>
  );
}

/**
 * Compile-time contract verification: `pnpm typecheck` fails if any of these
 * primitives are rendered without a required accessible name prop.
 */
export function _typecheckAccessibleNameContracts() {
  return (
    <>
      {/* @ts-expect-error PromptToggle requires aria-label or aria-labelledby */}
      <PromptToggle enabled={false} onChange={() => {}} />
      {/* @ts-expect-error IconButton requires label */}
      <IconButton>
        <Search />
      </IconButton>
      {/* @ts-expect-error Button forbids icon sizes; use IconButton */}
      <Button size="icon">
        <Search />
      </Button>
      {/* @ts-expect-error Button forbids icon-xs size; use IconButton */}
      <Button size="icon-xs">
        <Search />
      </Button>
      {/* @ts-expect-error JsonEditor requires ariaLabel or ariaLabelledBy */}
      <JsonEditor value="{}" onChange={() => {}} />
      <Select value="a">
        {/* @ts-expect-error SelectTrigger requires aria-label or aria-labelledby */}
        <SelectTrigger>
          <SelectValue />
        </SelectTrigger>
      </Select>
    </>
  );
}

describe("Shared UI primitives accessible name contracts", () => {
  it("IconButton sets aria-label, optional title, and marks decorative icons aria-hidden", () => {
    const { rerender } = render(
      <IconButton label="Search sessions">
        <Search className="size-4" />
      </IconButton>,
    );

    const button = screen.getByRole("button", { name: "Search sessions" });
    expect(button).toHaveAttribute("aria-label", "Search sessions");
    expect(button).not.toHaveAttribute("title");
    expect(button.querySelector("svg")).toHaveAttribute("aria-hidden", "true");

    rerender(
      <IconButton label="Edit item" title="Edit this item">
        <Search className="size-4" />
      </IconButton>,
    );
    const titledButton = screen.getByRole("button", { name: "Edit item" });
    expect(titledButton).toHaveAttribute("title", "Edit this item");
  });

  it("PromptListItem links PromptToggle to prompt heading and names Edit/Delete buttons", () => {
    render(
      <PromptListItem
        id="p1"
        prompt={{
          id: "p1",
          name: "Code Reviewer",
          content: "Review code carefully",
          description: "Reviews pull requests",
          enabled: true,
        }}
        onToggle={vi.fn()}
        onEdit={vi.fn()}
        onDelete={vi.fn()}
      />,
    );

    const toggle = screen.getByRole("switch", { name: "Code Reviewer" });
    expect(toggle).toHaveAttribute("aria-checked", "true");
    expect(toggle).toHaveAttribute("aria-labelledby");
    expect(toggle.querySelector("span")).toHaveAttribute("aria-hidden", "true");

    const editBtn = screen.getByRole("button", { name: "common.edit" });
    expect(editBtn).toHaveAttribute("title", "common.edit");
    expect(editBtn.querySelector("svg")).toHaveAttribute("aria-hidden", "true");

    const deleteBtn = screen.getByRole("button", { name: "common.delete" });
    expect(deleteBtn).toHaveAttribute("title", "common.delete");
    expect(deleteBtn.querySelector("svg")).toHaveAttribute(
      "aria-hidden",
      "true",
    );
  });

  it("ProviderActions exposes accessible names on all icon-only action buttons", () => {
    render(
      <ProviderActions
        appId="claude"
        isCurrent={false}
        onSwitch={vi.fn()}
        onEdit={vi.fn()}
        onDuplicate={vi.fn()}
        onTest={vi.fn()}
        onConfigureUsage={vi.fn()}
        onOpenTerminal={vi.fn()}
        onDelete={vi.fn()}
      />,
    );

    expect(screen.getByRole("button", { name: "common.edit" })).toHaveAttribute(
      "aria-label",
      "common.edit",
    );
    expect(
      screen.getByRole("button", { name: "provider.duplicate" }),
    ).toHaveAttribute("aria-label", "provider.duplicate");
    expect(screen.getByRole("button", { name: "检测连通" })).toHaveAttribute(
      "aria-label",
      "检测连通",
    );
    expect(
      screen.getByRole("button", { name: "provider.configureUsage" }),
    ).toHaveAttribute("aria-label", "provider.configureUsage");
    expect(screen.getByRole("button", { name: "打开终端" })).toHaveAttribute(
      "aria-label",
      "打开终端",
    );
    expect(
      screen.getByRole("button", { name: "common.delete" }),
    ).toHaveAttribute("aria-label", "common.delete");
  });

  it("ProviderCard multi-plan toggle exposes accessible name and aria-expanded", async () => {
    const user = userEvent.setup();

    render(
      withQueryClient(
        <ProviderCard
          provider={{
            id: "prov-1",
            name: "Multi-Plan Provider",
            settingsConfig: {},
            meta: {
              usage_script: {
                enabled: true,
                language: "javascript",
                code: "return []",
              },
            },
          }}
          isCurrent={true}
          appId="claude"
          onSwitch={vi.fn()}
          onEdit={vi.fn()}
          onDelete={vi.fn()}
          onDuplicate={vi.fn()}
          onConfigureUsage={vi.fn()}
          onOpenWebsite={vi.fn()}
          isProxyRunning={false}
        />,
      ),
    );

    const collapseButton = screen.getByRole("button", { name: "收起" });
    expect(collapseButton).toHaveAttribute("aria-expanded", "true");

    await user.click(collapseButton);

    const expandButton = screen.getByRole("button", { name: "展开" });
    expect(expandButton).toHaveAttribute("aria-expanded", "false");
  });

  it("Settings SelectTriggers expose programmatic names via aria-labelledby", async () => {
    vi.spyOn(settingsApi, "getLogConfig").mockResolvedValue({
      enabled: true,
      level: "info",
    });

    const { unmount } = render(
      <TerminalSettings value="terminal" onChange={vi.fn()} />,
    );
    expect(
      screen.getByRole("combobox", { name: "settings.terminal.title" }),
    ).toHaveAttribute("aria-labelledby");
    unmount();

    const logRender = render(<LogConfigPanel />);
    const logCombobox = await screen.findByRole("combobox", {
      name: "settings.advanced.logConfig.level",
    });
    expect(logCombobox).toHaveAttribute("aria-labelledby");
    logRender.unmount();

    const backupRender = render(
      <BackupListSection
        backupIntervalHours={24}
        backupRetainCount={10}
        onSettingsChange={vi.fn()}
      />,
    );
    expect(
      screen.getByRole("combobox", { name: "Auto-backup Interval" }),
    ).toHaveAttribute("aria-labelledby");
    expect(
      screen.getByRole("combobox", { name: "Backup Retention" }),
    ).toHaveAttribute("aria-labelledby");
    backupRender.unmount();

    render(withQueryClient(<WebdavSyncSection />));
    expect(
      screen.getByRole("combobox", { name: "settings.syncType.label" }),
    ).toHaveAttribute("aria-labelledby");
    expect(
      screen.getByRole("combobox", {
        name: "settings.webdavSync.presets.label",
      }),
    ).toHaveAttribute("aria-labelledby");
  });

  it("SessionManagerPage icon-only buttons expose accessible names", async () => {
    const user = userEvent.setup();
    setSessionFixtures(
      [
        {
          providerId: "codex",
          sessionId: "sess-1",
          title: "Test Session",
          projectDir: "/tmp/project",
          sourcePath: "/tmp/project/sess-1.jsonl",
          resumeCommand: "codex resume sess-1",
          createdAt: Date.now(),
          lastActiveAt: Date.now(),
        },
      ],
      {},
    );

    render(withQueryClient(<SessionManagerPage appId="codex" />));

    const searchBtn = await screen.findByRole("button", {
      name: "sessionManager.searchSessions",
    });
    expect(searchBtn).toBeInTheDocument();

    expect(
      screen.getByRole("button", { name: "common.refresh" }),
    ).toBeInTheDocument();

    const copyBtn = await screen.findByRole("button", { name: "复制命令" });
    expect(copyBtn).toBeInTheDocument();

    await user.click(searchBtn);
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: "common.close" }),
      ).toBeInTheDocument();
    });
  });

  it("SelectTrigger with aria-label exposes accessible name", () => {
    render(
      <Select value="auto">
        <SelectTrigger aria-label="Claude Code Shell">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="auto">Auto</SelectItem>
        </SelectContent>
      </Select>,
    );

    const combobox = screen.getByRole("combobox", {
      name: "Claude Code Shell",
    });
    expect(combobox).toHaveAttribute("aria-label", "Claude Code Shell");
    expect(combobox.querySelector("svg")).toHaveAttribute(
      "aria-hidden",
      "true",
    );
  });

  it("GlobalProxySettings password visibility toggle is keyboard-reachable and named", async () => {
    const user = userEvent.setup();

    render(withQueryClient(<GlobalProxySettings />));

    const toggleButton = await screen.findByRole("button", {
      name: "Show password",
    });
    expect(toggleButton).not.toHaveAttribute("tabindex", "-1");

    await user.click(toggleButton);
    expect(
      screen.getByRole("button", { name: "Hide password" }),
    ).toBeInTheDocument();
  });

  it("RectifierConfigPanel pairs all 8 switches with accessible labels and descriptions", async () => {
    vi.spyOn(settingsApi, "getRectifierConfig").mockResolvedValue({
      enabled: true,
      requestThinkingSignature: true,
      requestThinkingBudget: true,
      requestMediaFallback: true,
      requestMediaHeuristic: true,
    });
    vi.spyOn(settingsApi, "getOptimizerConfig").mockResolvedValue({
      enabled: true,
      thinkingOptimizer: true,
      cacheInjection: true,
    });

    render(<RectifierConfigPanel />);

    const enabledSwitch = await screen.findByRole("switch", {
      name: "settings.advanced.rectifier.enabled",
    });
    expect(enabledSwitch).toHaveAttribute("aria-describedby");

    const switches = screen.getAllByRole("switch");
    expect(switches).toHaveLength(8);
    for (const sw of switches) {
      expect(sw.id).toBeTruthy();
    }
  });

  it("WebdavSyncSection pairs inputs with explicit labels and hints", () => {
    render(withQueryClient(<WebdavSyncSection />));

    expect(
      screen.getByLabelText("settings.webdavSync.baseUrl"),
    ).toBeInTheDocument();
    expect(
      screen.getByLabelText("settings.webdavSync.username"),
    ).toBeInTheDocument();
    expect(
      screen.getByLabelText("settings.webdavSync.password"),
    ).toBeInTheDocument();
    const remoteRoot = screen.getByLabelText("settings.webdavSync.remoteRoot");
    expect(remoteRoot).toHaveAttribute("aria-describedby");
    const profile = screen.getByLabelText("settings.webdavSync.profile");
    expect(profile).toHaveAttribute("aria-describedby");
  });

  it("McpWizardModal groups type radios in a fieldset with legend and labels all fields", () => {
    render(
      <McpWizardModal isOpen={true} onClose={vi.fn()} onApply={vi.fn()} />,
    );

    const group = screen.getByRole("group", { name: /mcp\.wizard\.type/ });
    expect(group.tagName).toBe("FIELDSET");
    const radios = screen.getAllByRole("radio");
    expect(radios).toHaveLength(3);
    const sharedName = radios[0].getAttribute("name");
    expect(sharedName).toBeTruthy();
    for (const radio of radios) {
      expect(radio).toHaveAttribute("name", sharedName);
    }

    expect(screen.getByLabelText(/mcp\.form\.title/)).toBeInTheDocument();
    expect(screen.getByLabelText(/mcp\.wizard\.command/)).toBeInTheDocument();
    expect(screen.getByLabelText("mcp.wizard.args")).toBeInTheDocument();
    expect(screen.getByLabelText("mcp.wizard.env")).toBeInTheDocument();
  });
});
