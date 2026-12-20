import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CollapsibleSection } from "@/components/ui/collapsible";
import { Switch } from "@/components/ui/switch";
import { Label } from "@/components/ui/label";
import EndpointSpeedTest from "@/components/providers/forms/EndpointSpeedTest";
import DailyMemoryPanel from "@/components/workspace/DailyMemoryPanel";
import WorkspaceFilesPanel from "@/components/workspace/WorkspaceFilesPanel";

vi.mock("@/lib/api/workspace", () => ({
  workspaceApi: {
    listDailyMemoryFiles: vi.fn().mockResolvedValue([]),
    searchDailyMemoryFiles: vi.fn().mockResolvedValue([]),
    readDailyMemoryFile: vi.fn().mockResolvedValue(""),
    writeDailyMemoryFile: vi.fn().mockResolvedValue(undefined),
    deleteDailyMemoryFile: vi.fn().mockResolvedValue(undefined),
    openWorkspaceDirectory: vi.fn().mockResolvedValue(undefined),
    readWorkspaceFile: vi.fn().mockResolvedValue(null),
    writeWorkspaceFile: vi.fn().mockResolvedValue(undefined),
    getWorkspaceDirectoryPath: vi
      .fn()
      .mockResolvedValue("/tmp/openclaw-workspace"),
  },
}));

describe("Keyboard access and non-nested interactive controls", () => {
  describe("CollapsibleSection", () => {
    it("toggles with keyboard Enter/Space and keeps sibling actions outside the trigger button", async () => {
      const user = userEvent.setup();
      const onActionClick = vi.fn();

      function Harness() {
        const [open, setOpen] = useState(false);
        const [checked, setChecked] = useState(false);
        return (
          <CollapsibleSection
            open={open}
            onOpenChange={setOpen}
            title="Advanced Config"
            actions={
              <div className="flex items-center gap-2">
                <Switch
                  id="enable-advanced"
                  checked={checked}
                  onCheckedChange={(val) => {
                    setChecked(val);
                    onActionClick(val);
                  }}
                />
                <Label htmlFor="enable-advanced">Enable</Label>
              </div>
            }
          >
            <div>Section details content</div>
          </CollapsibleSection>
        );
      }

      render(<Harness />);

      const trigger = screen.getByRole("button", { name: /Advanced Config/i });
      const toggleSwitch = screen.getByRole("switch", { name: /Enable/i });

      expect(trigger).toHaveAttribute("aria-expanded", "false");
      expect(trigger.className).toContain("focus-ring");
      // Sibling action MUST NOT be nested inside the collapsible trigger button
      expect(trigger.contains(toggleSwitch)).toBe(false);
      expect(trigger.querySelector("button, [role='switch']")).toBeNull();

      await user.tab();
      expect(document.activeElement).toBe(trigger);

      await user.keyboard("{Enter}");
      expect(trigger).toHaveAttribute("aria-expanded", "true");
      expect(screen.getByText("Section details content")).toBeVisible();

      await user.keyboard(" ");
      expect(trigger).toHaveAttribute("aria-expanded", "false");

      // Activating sibling switch must not toggle the collapsible section
      await user.click(toggleSwitch);
      expect(onActionClick).toHaveBeenCalledWith(true);
      expect(trigger).toHaveAttribute("aria-expanded", "false");
    });
  });

  describe("EndpointSpeedTest", () => {
    it("uses a native button with aria-pressed for endpoint selection and keeps delete button as a sibling", async () => {
      const user = userEvent.setup();
      const onChange = vi.fn();

      function Harness() {
        const [selected, setSelected] = useState("https://api.example.com");
        return (
          <EndpointSpeedTest
            appId="claude"
            value={selected}
            onChange={(url) => {
              setSelected(url);
              onChange(url);
            }}
            initialEndpoints={[
              { url: "https://api.example.com", isCustom: false },
              { url: "https://custom.example.com", isCustom: true },
            ]}
            visible
            onClose={vi.fn()}
            autoSelect={false}
            onAutoSelectChange={vi.fn()}
          />
        );
      }

      render(<Harness />);

      const customEndpointBtn = screen.getByRole("button", {
        name: /https:\/\/custom\.example\.com/i,
      });
      expect(customEndpointBtn.tagName).toBe("BUTTON");
      expect(customEndpointBtn).toHaveAttribute("aria-pressed", "false");
      expect(customEndpointBtn.className).toContain("focus-ring");
      // Delete button must be a sibling, never nested inside the selection button
      expect(customEndpointBtn.querySelector("button")).toBeNull();

      await user.click(customEndpointBtn);
      expect(onChange).toHaveBeenCalledWith("https://custom.example.com");
      expect(customEndpointBtn).toHaveAttribute("aria-pressed", "true");
    });
  });

  describe("Workspace directory controls", () => {
    it("renders DailyMemoryPanel directory trigger as a native button with focus-ring", async () => {
      const user = userEvent.setup();
      render(<DailyMemoryPanel isOpen onClose={vi.fn()} />);

      const dirButton = await screen.findByRole("button", {
        name: /~\/\.openclaw\/workspace\/memory/i,
      });
      expect(dirButton.tagName).toBe("BUTTON");
      expect(dirButton.className).toContain("focus-ring");

      const searchToggle = screen.getByRole("button", {
        name: /workspace\.dailyMemory\.searchScopeHint/i,
      });
      await user.click(searchToggle);

      const searchInput = await screen.findByRole("textbox");
      expect(searchInput).toHaveAccessibleName();
    });

    it("renders WorkspaceFilesPanel directory trigger as a native button with focus-ring", async () => {
      render(<WorkspaceFilesPanel />);

      const dirButton = await screen.findByRole("button", {
        name: /~\/\.openclaw\/workspace/i,
      });
      expect(dirButton.tagName).toBe("BUTTON");
      expect(dirButton.className).toContain("focus-ring");
      expect(within(dirButton).queryByRole("button")).toBeNull();
    });
  });
});
