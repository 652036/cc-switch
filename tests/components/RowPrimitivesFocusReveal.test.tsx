import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import {
  ListItemRow,
  ListItemRowActions,
} from "@/components/common/ListItemRow";
import { ModelsDevPickerDialog } from "@/components/usage/ModelsDevPickerDialog";
import EndpointSpeedTest from "@/components/providers/forms/EndpointSpeedTest";
import { OmoFormFields } from "@/components/providers/forms/OmoFormFields";
import { ProviderAdvancedConfig } from "@/components/providers/forms/ProviderAdvancedConfig";
import WorkspaceFilesPanel from "@/components/workspace/WorkspaceFilesPanel";
import DailyMemoryPanel from "@/components/workspace/DailyMemoryPanel";
import UnifiedMcpPanel from "@/components/mcp/UnifiedMcpPanel";
import UnifiedSkillsPanel from "@/components/skills/UnifiedSkillsPanel";
import { UniversalProviderCard } from "@/components/universal/UniversalProviderCard";
import { SessionMessageItem } from "@/components/sessions/SessionMessageItem";
import type { McpServer, UniversalProvider } from "@/types";
import type { InstalledSkill, SkillUpdateInfo } from "@/lib/api/skills";

const mocks = vi.hoisted(() => ({
  fetchModelsDevPricing: vi.fn(),
  updateModelPricing: vi.fn(),
  workspaceOpenDirectory: vi.fn(),
  workspaceReadFile: vi.fn(),
  workspaceListDailyMemoryFiles: vi.fn(),
  workspaceSearchDailyMemoryFiles: vi.fn(),
  workspaceReadDailyMemoryFile: vi.fn(),
  workspaceDeleteDailyMemoryFile: vi.fn(),
  mcpServers: {} as Record<string, McpServer>,
  installedSkills: [] as InstalledSkill[],
  skillUpdates: [] as SkillUpdateInfo[],
  updateSkill: vi.fn(),
  uninstallSkill: vi.fn(),
  deleteMcpServer: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: string | { defaultValue?: string }) =>
      typeof options === "string" ? options : (options?.defaultValue ?? key),
  }),
}));

vi.mock("sonner", () => ({
  toast: {
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    info: vi.fn(),
  },
}));

vi.mock("@/lib/modelsDevPricing", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("@/lib/modelsDevPricing")>();
  return {
    ...actual,
    fetchModelsDevPricing: (...args: unknown[]) =>
      mocks.fetchModelsDevPricing(...args),
  };
});

vi.mock("@/lib/query/usage", () => ({
  useUpdateModelPricing: () => ({
    mutateAsync: mocks.updateModelPricing,
    isPending: false,
  }),
}));

vi.mock("@/lib/api/workspace", () => ({
  workspaceApi: {
    openDirectory: (...args: unknown[]) =>
      mocks.workspaceOpenDirectory(...args),
    readFile: (...args: unknown[]) => mocks.workspaceReadFile(...args),
    writeFile: vi.fn(),
    listDailyMemoryFiles: (...args: unknown[]) =>
      mocks.workspaceListDailyMemoryFiles(...args),
    searchDailyMemoryFiles: (...args: unknown[]) =>
      mocks.workspaceSearchDailyMemoryFiles(...args),
    readDailyMemoryFile: (...args: unknown[]) =>
      mocks.workspaceReadDailyMemoryFile(...args),
    writeDailyMemoryFile: vi.fn(),
    deleteDailyMemoryFile: (...args: unknown[]) =>
      mocks.workspaceDeleteDailyMemoryFile(...args),
  },
}));

vi.mock("@/hooks/useMcp", () => ({
  useAllMcpServers: () => ({
    data: mocks.mcpServers,
    isLoading: false,
  }),
  useToggleMcpApp: () => ({
    mutateAsync: vi.fn(),
    isPending: false,
    variables: undefined,
  }),
  useBulkToggleMcpApp: () => ({
    mutateAsync: vi.fn(),
    isPending: false,
    variables: undefined,
  }),
  useDeleteMcpServer: () => ({ mutateAsync: mocks.deleteMcpServer }),
  useImportMcpFromApps: () => ({ mutateAsync: vi.fn() }),
}));

vi.mock("@/components/mcp/McpFormModal", () => ({
  default: () => null,
}));

vi.mock("@/hooks/useSkills", () => ({
  useInstalledSkills: () => ({
    data: mocks.installedSkills,
    isLoading: false,
  }),
  useSkillBackups: () => ({
    data: [],
    refetch: vi.fn(),
    isFetching: false,
  }),
  useDeleteSkillBackup: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useRestoreSkillBackup: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useToggleSkillApp: () => ({
    mutateAsync: vi.fn(),
    isPending: false,
    variables: undefined,
  }),
  useBulkToggleSkillApp: () => ({
    mutateAsync: vi.fn(),
    isPending: false,
    variables: undefined,
  }),
  useUninstallSkill: () => ({ mutateAsync: mocks.uninstallSkill }),
  useScanUnmanagedSkills: () => ({
    refetch: vi.fn(),
    isFetching: false,
  }),
  useImportSkillsFromApps: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useInstallSkillsFromZip: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useCheckSkillUpdates: () => ({
    data: mocks.skillUpdates,
    refetch: vi.fn(),
    isFetching: false,
  }),
  useUpdateSkill: () => ({ mutateAsync: mocks.updateSkill, isPending: false }),
}));

vi.mock("@/lib/api/vscode", () => ({
  vscodeApi: {
    openExternal: vi.fn(),
    testApiEndpoints: vi.fn(),
    getCustomEndpoints: vi.fn().mockResolvedValue([]),
    addCustomEndpoint: vi.fn(),
    removeCustomEndpoint: vi.fn(),
    updateEndpointLastUsed: vi.fn(),
  },
}));

vi.mock("@/components/MarkdownEditor", () => ({
  default: ({ value }: { value: string }) => (
    <textarea aria-label="Markdown editor" defaultValue={value} />
  ),
}));

function assertNoNestedInteractive(container: HTMLElement) {
  const interactiveElements = container.querySelectorAll(
    "button, a[href], input, select, textarea, [role='switch'], [role='combobox']",
  );
  for (const el of interactiveElements) {
    const ancestorButton = el.parentElement?.closest("button");
    expect(ancestorButton).toBeNull();
  }
}

function createQueryClient() {
  return new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
}

describe("Shared accessible row primitives and focus-reveal classes", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.mcpServers = {};
    mocks.installedSkills = [];
    mocks.skillUpdates = [];
    mocks.workspaceReadFile.mockResolvedValue(null);
    mocks.workspaceListDailyMemoryFiles.mockResolvedValue([]);
    mocks.workspaceSearchDailyMemoryFiles.mockResolvedValue([]);
    mocks.workspaceReadDailyMemoryFile.mockResolvedValue("# Entry");
  });

  it("ListItemRowActions applies focus-reveal by default and opacity-100 when alwaysVisible is true", () => {
    render(
      <div>
        <ListItemRow>
          <span>Default Row</span>
          <ListItemRowActions data-testid="default-actions">
            <button type="button">Edit</button>
          </ListItemRowActions>
        </ListItemRow>
        <ListItemRow isLast>
          <span>Pinned Row</span>
          <ListItemRowActions data-testid="pinned-actions" alwaysVisible>
            <button type="button">Update</button>
          </ListItemRowActions>
        </ListItemRow>
      </div>,
    );

    const defaultActions = screen.getByTestId("default-actions");
    expect(defaultActions).toHaveClass("focus-reveal");
    expect(defaultActions).not.toHaveClass("opacity-100");

    const pinnedActions = screen.getByTestId("pinned-actions");
    expect(pinnedActions).toHaveClass("opacity-100");
    expect(pinnedActions).not.toHaveClass("focus-reveal");
  });

  it("ModelsDevPickerDialog renders native focusable button rows with aria-pressed toggled by Enter and Space", async () => {
    const user = userEvent.setup();
    mocks.fetchModelsDevPricing.mockResolvedValue({
      anthropic: {
        id: "anthropic",
        name: "Anthropic",
        models: {
          "claude-sonnet-4": {
            id: "claude-sonnet-4",
            name: "Claude Sonnet 4",
            cost: { input: 3, output: 15 },
          },
        },
      },
    });

    const queryClient = createQueryClient();
    render(
      <QueryClientProvider client={queryClient}>
        <ModelsDevPickerDialog
          open={true}
          onClose={vi.fn()}
          onImported={vi.fn()}
        />
      </QueryClientProvider>,
    );

    const modelRow = await screen.findByRole("button", {
      name: /Claude Sonnet 4/i,
    });
    expect(modelRow.tagName).toBe("BUTTON");
    expect(modelRow).toHaveClass("focus-ring");
    expect(modelRow).toHaveAttribute("aria-pressed", "false");

    modelRow.focus();
    expect(modelRow).toHaveFocus();

    await user.keyboard("{Enter}");
    expect(modelRow).toHaveAttribute("aria-pressed", "true");

    await user.keyboard(" ");
    expect(modelRow).toHaveAttribute("aria-pressed", "false");
  });

  it("EndpointSpeedTest splits endpoint rows into sibling selection and focus-revealed remove buttons", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();

    const { container } = render(
      <EndpointSpeedTest
        appId="claude"
        value="https://api.first.example.com"
        onChange={onChange}
        initialEndpoints={[
          { url: "https://api.first.example.com", isCustom: true },
          { url: "https://api.second.example.com", isCustom: true },
        ]}
        visible={true}
        onClose={vi.fn()}
        autoSelect={false}
        onAutoSelectChange={vi.fn()}
      />,
    );

    assertNoNestedInteractive(container);

    const addButton = screen.getByRole("button", { name: "添加端点" });
    expect(addButton).toHaveAttribute("aria-label", "添加端点");

    const firstRowBtn = screen.getByRole("button", {
      name: /https:\/\/api\.first\.example\.com/i,
    });
    const secondRowBtn = screen.getByRole("button", {
      name: /https:\/\/api\.second\.example\.com/i,
    });
    const removeButtons = screen.getAllByRole("button", { name: "移除端点" });

    expect(firstRowBtn).toHaveAttribute("aria-pressed", "true");
    expect(firstRowBtn).toHaveClass("focus-ring");
    expect(secondRowBtn).toHaveAttribute("aria-pressed", "false");
    expect(removeButtons).toHaveLength(2);
    expect(removeButtons[0]).toHaveClass("focus-reveal");
    expect(firstRowBtn.contains(removeButtons[0])).toBe(false);

    secondRowBtn.focus();
    await user.keyboard("{Enter}");
    expect(onChange).toHaveBeenCalledWith("https://api.second.example.com");

    await user.tab();
    expect(removeButtons[1]).toHaveFocus();
    await user.keyboard(" ");
    expect(
      screen.queryByRole("button", {
        name: /https:\/\/api\.second\.example\.com/i,
      }),
    ).not.toBeInTheDocument();
  });

  it("OmoFormFields renders ModelCombobox clear button as a keyboard-reachable sibling with no nested buttons", async () => {
    const user = userEvent.setup();
    const onAgentsChange = vi.fn();
    const queryClient = createQueryClient();

    const { container } = render(
      <QueryClientProvider client={queryClient}>
        <OmoFormFields
          modelOptions={[{ value: "openai/gpt-5", label: "GPT-5" }]}
          agents={{ sisyphus: { model: "openai/gpt-5" } }}
          onAgentsChange={onAgentsChange}
          categories={{}}
          onCategoriesChange={vi.fn()}
          otherFieldsStr=""
          onOtherFieldsStrChange={vi.fn()}
        />
      </QueryClientProvider>,
    );

    assertNoNestedInteractive(container);

    const clearButton = screen.getByRole("button", { name: "Clear" });
    const combobox = screen.getAllByRole("combobox")[0];

    expect(combobox).toHaveClass("focus-ring");
    expect(combobox.contains(clearButton)).toBe(false);

    combobox.focus();
    await user.tab();
    expect(clearButton).toHaveFocus();

    await user.keyboard("{Enter}");
    expect(onAgentsChange).toHaveBeenCalled();
  });

  it("ProviderAdvancedConfig uses sibling Collapsible trigger and Switch with valid aria-expanded", async () => {
    const user = userEvent.setup();
    const onPricingConfigChange = vi.fn();

    const { container } = render(
      <ProviderAdvancedConfig
        pricingConfig={{
          enabled: false,
          pricingModelSource: "inherit",
        }}
        onPricingConfigChange={onPricingConfigChange}
      />,
    );

    assertNoNestedInteractive(container);

    const trigger = screen.getByRole("button", { name: /计费配置/i });
    const switchControl = screen.getByRole("switch", {
      name: /使用单独配置/i,
    });

    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveClass("focus-ring");
    expect(trigger.contains(switchControl)).toBe(false);

    trigger.focus();
    await user.keyboard("{Enter}");
    expect(trigger).toHaveAttribute("aria-expanded", "true");

    await user.tab();
    expect(switchControl).toHaveFocus();
    await user.keyboard(" ");
    expect(onPricingConfigChange).toHaveBeenCalledWith({
      enabled: true,
      pricingModelSource: "inherit",
    });
  });

  it("WorkspaceFilesPanel directory path shortcut is a native Button operable via Enter and Space", async () => {
    const user = userEvent.setup();
    render(<WorkspaceFilesPanel />);

    const dirButton = screen.getByRole("button", {
      name: /workspace\.openDirectory: ~\/\.openclaw\/workspace\//i,
    });
    expect(dirButton.tagName).toBe("BUTTON");
    expect(dirButton).toHaveClass("focus-ring");

    dirButton.focus();
    await user.keyboard("{Enter}");
    await user.keyboard(" ");
    expect(mocks.workspaceOpenDirectory).toHaveBeenCalledTimes(2);
    expect(mocks.workspaceOpenDirectory).toHaveBeenCalledWith("workspace");
  });

  it("DailyMemoryPanel uses native Button directory trigger and sibling open/delete buttons with focus-reveal", async () => {
    const user = userEvent.setup();
    mocks.workspaceListDailyMemoryFiles.mockResolvedValue([
      {
        filename: "2026-12-10.md",
        date: "2026-12-10",
        sizeBytes: 128,
        modifiedAt: 1733800000,
        preview: "Notes from today",
      },
    ]);

    const { container } = render(
      <DailyMemoryPanel isOpen={true} onClose={vi.fn()} />,
    );

    const openFileBtn = await screen.findByRole("button", {
      name: /2026-12-10/i,
    });
    assertNoNestedInteractive(container);

    const dirButton = screen.getByRole("button", {
      name: /workspace\.openDirectory: ~\/\.openclaw\/workspace\/memory\//i,
    });
    expect(dirButton.tagName).toBe("BUTTON");
    dirButton.focus();
    await user.keyboard("{Enter}");
    expect(mocks.workspaceOpenDirectory).toHaveBeenCalledWith("memory");

    const deleteButton = screen.getByRole("button", { name: "common.delete" });
    expect(openFileBtn.contains(deleteButton)).toBe(false);
    expect(deleteButton.parentElement).toHaveClass("focus-reveal");

    openFileBtn.focus();
    await user.tab();
    expect(deleteButton).toHaveFocus();
    await user.keyboard("{Enter}");

    expect(
      await screen.findByText("workspace.dailyMemory.confirmDeleteTitle"),
    ).toBeInTheDocument();
  });

  it("UnifiedMcpPanel uses focus-reveal on row actions with explicit aria-labels", async () => {
    const user = userEvent.setup();
    mocks.mcpServers = {
      filesystem: {
        id: "filesystem",
        name: "Filesystem",
        docs: "https://example.com/docs",
        server: { type: "stdio", command: "npx" },
        apps: {
          claude: true,
          codex: false,
          gemini: false,
          opencode: false,
          openclaw: false,
          hermes: false,
        },
      },
    };

    render(<UnifiedMcpPanel onOpenChange={vi.fn()} />);

    const editButton = screen.getByRole("button", { name: "common.edit" });
    const deleteButton = screen.getByRole("button", { name: "common.delete" });
    const docsButton = screen.getByRole("button", {
      name: "mcp.presets.docs",
    });

    expect(editButton.parentElement).toHaveClass("focus-reveal");
    expect(deleteButton.parentElement).toHaveClass("focus-reveal");
    expect(docsButton).toHaveAttribute("aria-label", "mcp.presets.docs");

    deleteButton.focus();
    expect(deleteButton).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(
        screen.getByText("mcp.unifiedPanel.deleteServer"),
      ).toBeInTheDocument();
    });
  });

  it("UnifiedSkillsPanel uses focus-reveal by default and preserves alwaysVisible when hasUpdate is true", () => {
    mocks.installedSkills = [
      {
        id: "skill-a",
        name: "Skill A",
        directory: "skill-a",
        installedAt: 1,
        updatedAt: 1,
        apps: {
          claude: true,
          codex: false,
          gemini: false,
          opencode: false,
          openclaw: false,
          hermes: false,
          pi: false,
        },
      },
      {
        id: "skill-b",
        name: "Skill B",
        directory: "skill-b",
        installedAt: 2,
        updatedAt: 2,
        apps: {
          claude: true,
          codex: false,
          gemini: false,
          opencode: false,
          openclaw: false,
          hermes: false,
          pi: false,
        },
      },
    ];
    mocks.skillUpdates = [
      {
        id: "skill-b",
        name: "Skill B",
        currentHash: "aaa",
        remoteHash: "bbb",
      },
    ];

    render(
      <UnifiedSkillsPanel onOpenDiscovery={vi.fn()} currentApp="claude" />,
    );

    const uninstallButtons = screen.getAllByRole("button", {
      name: "skills.uninstall",
    });
    const updateButton = screen.getByRole("button", { name: "skills.update" });

    expect(uninstallButtons).toHaveLength(2);
    // skill-a has no update -> focus-reveal
    expect(uninstallButtons[0].parentElement).toHaveClass("focus-reveal");
    // skill-b has update -> alwaysVisible (opacity-100, not focus-reveal)
    expect(updateButton.parentElement).toHaveClass("opacity-100");
    expect(updateButton.parentElement).not.toHaveClass("focus-reveal");
    expect(uninstallButtons[1].parentElement).toHaveClass("opacity-100");
  });

  it("UniversalProviderCard uses focus-reveal and provides explicit aria-labels operable via keyboard", async () => {
    const user = userEvent.setup();
    const onSync = vi.fn();
    const onDuplicate = vi.fn();
    const onEdit = vi.fn();
    const onDelete = vi.fn();
    const provider: UniversalProvider = {
      id: "up-1",
      name: "Universal One",
      providerType: "newapi",
      apps: { claude: true, codex: false, gemini: false },
      baseUrl: "https://api.universal.example.com",
      apiKey: "secret",
      models: {},
    };

    render(
      <UniversalProviderCard
        provider={provider}
        onSync={onSync}
        onDuplicate={onDuplicate}
        onEdit={onEdit}
        onDelete={onDelete}
      />,
    );

    const syncBtn = screen.getByRole("button", { name: "同步到应用" });
    const duplicateBtn = screen.getByRole("button", { name: "复制" });
    const editBtn = screen.getByRole("button", { name: "编辑" });
    const deleteBtn = screen.getByRole("button", { name: "删除" });

    expect(syncBtn.parentElement).toHaveClass("focus-reveal");

    syncBtn.focus();
    await user.keyboard("{Enter}");
    expect(onSync).toHaveBeenCalledWith("up-1");

    await user.tab();
    expect(duplicateBtn).toHaveFocus();
    await user.keyboard(" ");
    expect(onDuplicate).toHaveBeenCalledWith(provider);

    await user.tab();
    expect(editBtn).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onEdit).toHaveBeenCalledWith(provider);

    await user.tab();
    expect(deleteBtn).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onDelete).toHaveBeenCalledWith("up-1");
  });

  it("SessionMessageItem copy button uses focus-reveal and triggers onCopy via keyboard", async () => {
    const user = userEvent.setup();
    const onCopy = vi.fn();

    render(
      <TooltipProvider>
        <SessionMessageItem
          message={{
            role: "assistant",
            content: "Hello keyboard user",
            ts: 1733800000000,
          }}
          isActive={false}
          onCopy={onCopy}
        />
      </TooltipProvider>,
    );

    const copyBtn = screen.getByRole("button", { name: "复制内容" });
    expect(copyBtn).toHaveClass("focus-reveal", "focus-ring");

    await user.tab();
    expect(copyBtn).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onCopy).toHaveBeenCalledWith("Hello keyboard user");
  });
});
