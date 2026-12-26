import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { TooltipProvider } from "@/components/ui/tooltip";
import { SessionItem } from "@/components/sessions/SessionItem";
import type { SessionMeta } from "@/types";

const mockUseRequestDetail = vi.fn();
vi.mock("@/lib/query/usage", () => ({
  useRequestDetail: (...args: unknown[]) => mockUseRequestDetail(...args),
}));

import { RequestDetailPanel } from "@/components/usage/RequestDetailPanel";

describe("Shared dialog close button & focusable session tooltips (WCAG 2.2)", () => {
  it("renders a built-in close button in DialogContent by default and triggers onOpenChange(false)", () => {
    const onOpenChange = vi.fn();
    render(
      <Dialog open onOpenChange={onOpenChange}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Sample Dialog</DialogTitle>
            <DialogDescription>Sample description</DialogDescription>
          </DialogHeader>
          <p>Body</p>
        </DialogContent>
      </Dialog>,
    );

    const closeBtn = screen.getByRole("button", { name: /close|关闭/i });
    expect(closeBtn).toBeInTheDocument();
    fireEvent.click(closeBtn);
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("omits the built-in close button when showCloseButton={false}", () => {
    render(
      <Dialog open onOpenChange={() => undefined}>
        <DialogContent showCloseButton={false}>
          <DialogHeader>
            <DialogTitle>Custom Header Dialog</DialogTitle>
            <DialogDescription>Custom description</DialogDescription>
          </DialogHeader>
          <p>Body</p>
        </DialogContent>
      </Dialog>,
    );

    expect(
      screen.queryByRole("button", { name: /close|关闭/i }),
    ).not.toBeInTheDocument();
  });

  it("exposes a close button and status region in RequestDetailPanel across loading, empty, and loaded states", () => {
    const onClose = vi.fn();

    mockUseRequestDetail.mockReturnValue({ data: undefined, isLoading: true });
    const { rerender } = render(
      <RequestDetailPanel requestId="req-1" onClose={onClose} />,
    );
    expect(screen.getByRole("status")).toHaveAttribute("aria-busy", "true");
    fireEvent.click(screen.getByRole("button", { name: /close|关闭/i }));
    expect(onClose).toHaveBeenCalledTimes(1);

    mockUseRequestDetail.mockReturnValue({ data: null, isLoading: false });
    rerender(<RequestDetailPanel requestId="req-1" onClose={onClose} />);
    fireEvent.click(screen.getByRole("button", { name: /close|关闭/i }));
    expect(onClose).toHaveBeenCalledTimes(2);

    mockUseRequestDetail.mockReturnValue({
      isLoading: false,
      data: {
        requestId: "req-1",
        providerId: "p1",
        providerName: "Test Provider",
        appType: "claude",
        model: "claude-sonnet-4",
        requestModel: "claude-sonnet-4",
        inputTokens: 100,
        outputTokens: 50,
        cacheReadTokens: 0,
        cacheCreationTokens: 0,
        inputCostUsd: "0.001",
        outputCostUsd: "0.002",
        cacheReadCostUsd: "0",
        cacheCreationCostUsd: "0",
        totalCostUsd: "0.003",
        costMultiplier: "1",
        latencyMs: 500,
        statusCode: 200,
        isStreaming: false,
        createdAt: Math.floor(Date.now() / 1000),
      },
    });
    rerender(<RequestDetailPanel requestId="req-1" onClose={onClose} />);
    fireEvent.click(screen.getByRole("button", { name: /close|关闭/i }));
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it("binds SessionItem tooltip trigger directly to the focusable session button", () => {
    const session: SessionMeta = {
      providerId: "claude",
      sessionId: "sess-123",
      title: "Fix accessibility regressions",
      projectDir: "/workspace/cc-switch",
      createdAt: Date.now(),
      lastActiveAt: Date.now(),
    };
    const onSelect = vi.fn();

    render(
      <TooltipProvider>
        <SessionItem
          session={session}
          isSelected={false}
          selectionMode={false}
          isChecked={false}
          onToggleChecked={() => undefined}
          onSelect={onSelect}
        />
      </TooltipProvider>,
    );

    const sessionBtn = screen.getByRole("button", {
      name: /Fix accessibility regressions/i,
    });
    expect(sessionBtn).toBeInTheDocument();
    expect(sessionBtn.getAttribute("data-state")).toBeTruthy();
    fireEvent.click(sessionBtn);
    expect(onSelect).toHaveBeenCalledWith("claude:sess-123:");
  });

  it("styles aria-disabled Button visually as disabled while remaining keyboard focusable", () => {
    render(<Button aria-disabled="true">Disabled Action</Button>);
    const btn = screen.getByRole("button", { name: "Disabled Action" });
    expect(btn).not.toBeDisabled();
    expect(btn).toHaveAttribute("aria-disabled", "true");
    expect(btn.className).toContain("aria-disabled:opacity-50");
  });
});
