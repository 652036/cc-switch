import { useState } from "react";
import { FormProvider, useForm } from "react-hook-form";
import { describe, expect, it, vi } from "vitest";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { FullScreenPanel } from "@/components/common/FullScreenPanel";
import { EnvWarningBanner } from "@/components/env/EnvWarningBanner";
import { AppSwitcher } from "@/components/AppSwitcher";
import { ProviderActions } from "@/components/providers/ProviderActions";
import { EndpointField } from "@/components/providers/forms/shared/EndpointField";
import { UsageTrendChart } from "@/components/usage/UsageTrendChart";
import MarkdownEditor from "@/components/MarkdownEditor";
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";

const mockUseUsageTrends = vi.fn();

vi.mock("@/lib/query/usage", () => ({
  useUsageTrends: (...args: unknown[]) => mockUseUsageTrends(...args),
}));

vi.mock("recharts", () => ({
  ResponsiveContainer: ({ children }: { children: React.ReactNode }) => (
    <div data-testid="mock-responsive-container">{children}</div>
  ),
  AreaChart: ({ children }: { children: React.ReactNode }) => (
    <div data-testid="mock-area-chart">{children}</div>
  ),
  Area: () => null,
  XAxis: () => null,
  YAxis: () => null,
  CartesianGrid: () => null,
  Tooltip: () => null,
  Legend: () => null,
}));

describe("Accessibility batch regressions", () => {
  describe("FullScreenPanel dialog semantics and focus management", () => {
    it("exposes dialog role, traps Tab focus, and restores focus on close", async () => {
      function Harness() {
        const [open, setOpen] = useState(false);
        return (
          <div>
            <button type="button" onClick={() => setOpen(true)}>
              Open panel
            </button>
            <FullScreenPanel
              isOpen={open}
              title="Settings Dialog"
              onClose={() => setOpen(false)}
              footer={
                <>
                  <button type="button">Save</button>
                  <input type="hidden" name="recordType" value="settings" />
                  <button type="button" tabIndex={-1}>
                    Programmatic action
                  </button>
                  <div hidden>
                    <button type="button">Hidden action</button>
                  </div>
                </>
              }
            >
              <button type="button">Middle action</button>
            </FullScreenPanel>
          </div>
        );
      }

      render(<Harness />);
      const trigger = screen.getByRole("button", { name: "Open panel" });
      trigger.focus();
      fireEvent.click(trigger);

      const dialog = screen.getByRole("dialog", { name: "Settings Dialog" });
      expect(dialog).toHaveAttribute("aria-modal", "true");

      const firstButton = within(dialog).getAllByRole("button")[0];
      const lastButton = within(dialog).getByRole("button", { name: "Save" });

      // Shift+Tab from first button wraps to last button
      firstButton.focus();
      fireEvent.keyDown(firstButton, { key: "Tab", shiftKey: true });
      expect(document.activeElement).toBe(lastButton);

      trigger.focus();
      expect(document.activeElement).toBe(lastButton);

      // Tab from last button wraps to first button
      fireEvent.keyDown(lastButton, { key: "Tab" });
      expect(document.activeElement).toBe(firstButton);

      // Escape closes and restores focus to trigger
      fireEvent.keyDown(document, { key: "Escape" });
      await waitFor(() => {
        expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
        expect(document.activeElement).toBe(trigger);
      });
    });

    it("allows nested dialogs to trap focus and handle Escape independently", async () => {
      const onClose = vi.fn();
      render(
        <FullScreenPanel isOpen title="Settings Dialog" onClose={onClose}>
          <input aria-label="Settings name" />
          <Dialog>
            <DialogTrigger>Open confirmation</DialogTrigger>
            <DialogContent aria-describedby={undefined} showCloseButton={false}>
              <DialogTitle>Confirmation</DialogTitle>
              <button type="button">Confirm</button>
              <button type="button">Cancel</button>
            </DialogContent>
          </Dialog>
        </FullScreenPanel>,
      );

      const nameInput = screen.getByRole("textbox", { name: "Settings name" });
      nameInput.focus();
      fireEvent.keyDown(nameInput, { key: "Escape" });
      expect(onClose).not.toHaveBeenCalled();

      const trigger = screen.getByRole("button", { name: "Open confirmation" });
      trigger.focus();
      fireEvent.click(trigger);
      const confirmation = await screen.findByRole("dialog", {
        name: "Confirmation",
      });
      const first = within(confirmation).getByRole("button", {
        name: "Confirm",
      });
      const last = within(confirmation).getByRole("button", { name: "Cancel" });

      last.focus();
      expect(document.activeElement).toBe(last);
      fireEvent.keyDown(last, { key: "Tab" });
      expect(document.activeElement).toBe(first);

      fireEvent.keyDown(first, { key: "Escape" });
      await waitFor(() => {
        expect(
          screen.queryByRole("dialog", { name: "Confirmation" }),
        ).toBeNull();
        expect(document.activeElement).toBe(trigger);
      });
      expect(
        screen.getByRole("dialog", { name: "Settings Dialog" }),
      ).toBeVisible();
      expect(onClose).not.toHaveBeenCalled();
    });
  });

  describe("EnvWarningBanner alert semantics", () => {
    it("renders role=alert, aria-expanded toggle, and labeled dismiss button", () => {
      const onDismiss = vi.fn();
      render(
        <EnvWarningBanner
          conflicts={[
            {
              varName: "ANTHROPIC_API_KEY",
              varValue: "sk-test",
              sourceType: "system",
              sourcePath: "/etc/profile",
            },
          ]}
          onDismiss={onDismiss}
          onDeleted={vi.fn()}
        />,
      );

      const alert = screen.getByRole("alert");
      expect(alert).toBeInTheDocument();
      expect(alert).toHaveClass("relative", "shrink-0");
      expect(alert).not.toHaveClass("fixed");
      expect(alert.className).not.toContain("z-[100]");
      expect(within(alert).queryByRole("heading")).not.toBeInTheDocument();

      const toggleBtn = within(alert)
        .getAllByRole("button")
        .find((btn) => btn.hasAttribute("aria-expanded"));
      expect(toggleBtn).toBeDefined();
      expect(toggleBtn).toHaveAttribute("aria-expanded", "false");

      fireEvent.click(toggleBtn!);
      expect(toggleBtn).toHaveAttribute("aria-expanded", "true");
      expect(alert.querySelector(".max-h-\\[35vh\\]")).toBeInTheDocument();

      const closeBtn = within(alert).getByRole("button", {
        name: /关闭|Close/i,
      });
      fireEvent.click(closeBtn);
      expect(onDismiss).toHaveBeenCalledTimes(1);
    });
  });

  describe("AppSwitcher navigation landmark", () => {
    it("uses a nav landmark and marks the active app with aria-current=page", () => {
      render(
        <AppSwitcher
          activeApp="claude"
          onSwitch={vi.fn()}
          visibleApps={{
            claude: true,
            "claude-desktop": false,
            codex: true,
            gemini: true,
            opencode: false,
            openclaw: false,
            grokbuild: false,
            hermes: false,
            pi: false,
          }}
        />,
      );

      const nav = screen.getByRole("navigation");
      expect(nav).toHaveAccessibleName();

      const claudeBtn = within(nav).getByRole("button", { name: /Claude/i });
      const codexBtn = within(nav).getByRole("button", { name: /Codex/i });
      expect(claudeBtn).toHaveAttribute("aria-current", "page");
      expect(codexBtn).not.toHaveAttribute("aria-current");
    });
  });

  describe("ProviderActions single-pointer reordering", () => {
    it("renders accessible move up/down buttons with boundary disabled states", () => {
      const onMoveUp = vi.fn();
      const onMoveDown = vi.fn();

      render(
        <ProviderActions
          appId="claude"
          isCurrent={false}
          onSwitch={vi.fn()}
          onEdit={vi.fn()}
          onDelete={vi.fn()}
          onMoveUp={onMoveUp}
          onMoveDown={onMoveDown}
          canMoveUp={false}
          canMoveDown={true}
        />,
      );

      const moveUpBtn = screen.getByRole("button", { name: /上移|Move up/i });
      const moveDownBtn = screen.getByRole("button", {
        name: /下移|Move down/i,
      });

      expect(moveUpBtn).toBeDisabled();
      expect(moveDownBtn).not.toBeDisabled();

      fireEvent.click(moveDownBtn);
      expect(onMoveDown).toHaveBeenCalledTimes(1);
      expect(onMoveUp).not.toHaveBeenCalled();
    });
  });

  describe("EndpointField target size", () => {
    it("renders the full URL switch with at least 24px height (h-6)", () => {
      function EndpointHarness() {
        const form = useForm({ defaultValues: { endpoint: "" } });
        return (
          <FormProvider {...form}>
            <EndpointField
              id="endpoint-test"
              label="API Endpoint"
              value="https://api.example.com"
              onChange={vi.fn()}
              placeholder="https://api.example.com"
              showFullUrlToggle={true}
              isFullUrl={false}
              onFullUrlChange={vi.fn()}
            />
          </FormProvider>
        );
      }

      render(<EndpointHarness />);

      const switchEl = screen.getByRole("switch");
      expect(switchEl.className).toContain("h-6");
    });
  });

  describe("MarkdownEditor accessible labeling", () => {
    it("forwards aria-label to the CodeMirror editable content element", () => {
      const { container } = render(
        <MarkdownEditor
          id="prompt-editor-test"
          value="# Hello"
          onChange={vi.fn()}
          ariaLabel="Prompt Markdown Editor"
        />,
      );

      const cmContent = container.querySelector(".cm-content");
      expect(cmContent).not.toBeNull();
      expect(cmContent).toHaveAttribute("aria-label", "Prompt Markdown Editor");
    });
  });

  describe("UsageTrendChart accessible data table alternative", () => {
    it("renders a status live region while loading", () => {
      mockUseUsageTrends.mockReturnValue({ data: undefined, isLoading: true });
      render(
        <UsageTrendChart
          range={{ preset: "7d" }}
          rangeLabel="7d"
          refreshIntervalMs={0}
        />,
      );

      const status = screen.getByRole("status");
      expect(status).toHaveAttribute("aria-live", "polite");
    });

    it("provides a semantic data table alternative and toggles visibility", () => {
      mockUseUsageTrends.mockReturnValue({
        isLoading: false,
        data: [
          {
            date: "2026-04-01",
            totalInputTokens: 1200,
            totalOutputTokens: 340,
            totalCacheCreationTokens: 0,
            totalCacheReadTokens: 0,
            totalCost: "0.05",
          },
        ],
      });

      render(
        <UsageTrendChart
          range={{ preset: "7d" }}
          rangeLabel="7d"
          refreshIntervalMs={0}
        />,
      );

      // Chart view is active by default, with sr-only table present for AT users
      const toggleBtn = screen.getByRole("button", {
        name: /查看数据表|View data table/i,
      });
      expect(toggleBtn).toHaveAttribute("aria-pressed", "false");

      const srTable = screen.getByRole("table");
      expect(srTable.closest(".sr-only")).not.toBeNull();

      // Clicking toggle reveals visible data table
      fireEvent.click(toggleBtn);
      expect(toggleBtn).toHaveAttribute("aria-pressed", "true");
      const visibleTable = screen.getByRole("table");
      expect(visibleTable.closest(".sr-only")).toBeNull();
      expect(within(visibleTable).getByText("1,200")).toBeInTheDocument();
      expect(within(visibleTable).getByText("340")).toBeInTheDocument();
    });
  });
});
