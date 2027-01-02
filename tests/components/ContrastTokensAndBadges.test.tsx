import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ProviderHealthBadge } from "@/components/providers/ProviderHealthBadge";
import { FailoverPriorityBadge } from "@/components/providers/FailoverPriorityBadge";
import { getRoleTone } from "@/components/sessions/utils";

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  const sNorm = s / 100;
  const lNorm = l / 100;
  const c = (1 - Math.abs(2 * lNorm - 1)) * sNorm;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = lNorm - c / 2;
  let r = 0;
  let g = 0;
  let b = 0;
  if (h < 60) [r, g, b] = [c, x, 0];
  else if (h < 120) [r, g, b] = [x, c, 0];
  else if (h < 180) [r, g, b] = [0, c, x];
  else if (h < 240) [r, g, b] = [0, x, c];
  else if (h < 300) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  return [r + m, g + m, b + m];
}

function relativeLuminance(rgb: [number, number, number]): number {
  const [r, g, b] = rgb.map((c) =>
    c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4),
  );
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrastRatio(
  fg: [number, number, number],
  bg: [number, number, number],
): number {
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

function parseCssBlockVars(css: string, selector: string): Record<string, [number, number, number]> {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = css.match(new RegExp(`${escaped}\\s*\\{([\\s\\S]*?)\\}`));
  if (!match) throw new Error(`Missing CSS block for ${selector}`);
  const vars: Record<string, [number, number, number]> = {};
  const re = /--([a-z0-9-]+)\s*:\s*([\d.]+)\s+([\d.]+)%\s+([\d.]+)%\s*;/gi;
  let m: RegExpExecArray | null;
  while ((m = re.exec(match[1]))) {
    vars[`--${m[1]}`] = hslToRgb(Number(m[2]), Number(m[3]), Number(m[4]));
  }
  return vars;
}

describe("WCAG 2.2 AA contrast tokens, semantic badges, and compact targets", () => {
  const cssPath = path.resolve(process.cwd(), "src/index.css");
  const css = fs.readFileSync(cssPath, "utf8");
  const lightVars = parseCssBlockVars(css, ":root");
  const darkVars = parseCssBlockVars(css, ".dark");

  it("ensures all light-mode semantic foreground tokens meet >= 4.5:1 contrast on paired surfaces and card/background", () => {
    const pairs: Array<[string, string]> = [
      ["--status-success", "--status-success-surface"],
      ["--status-warning", "--status-warning-surface"],
      ["--status-danger", "--status-danger-surface"],
      ["--status-info", "--status-info-surface"],
      ["--status-success", "--card"],
      ["--status-warning", "--card"],
      ["--status-danger", "--card"],
      ["--status-info", "--card"],
      ["--role-tool", "--card"],
      ["--role-tool", "--muted"],
    ];

    for (const [fg, bg] of pairs) {
      expect(lightVars[fg], `Missing light token ${fg}`).toBeDefined();
      expect(lightVars[bg], `Missing light token ${bg}`).toBeDefined();
      const ratio = contrastRatio(lightVars[fg], lightVars[bg]);
      expect(ratio, `Light contrast ${fg} on ${bg}`).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("ensures all dark-mode semantic foreground tokens meet >= 4.5:1 contrast on paired surfaces and card/background", () => {
    const pairs: Array<[string, string]> = [
      ["--status-success", "--status-success-surface"],
      ["--status-warning", "--status-warning-surface"],
      ["--status-danger", "--status-danger-surface"],
      ["--status-info", "--status-info-surface"],
      ["--status-success", "--card"],
      ["--status-warning", "--card"],
      ["--status-danger", "--card"],
      ["--status-info", "--card"],
      ["--role-tool", "--card"],
      ["--role-tool", "--muted"],
    ];

    for (const [fg, bg] of pairs) {
      expect(darkVars[fg], `Missing dark token ${fg}`).toBeDefined();
      expect(darkVars[bg], `Missing dark token ${bg}`).toBeDefined();
      const ratio = contrastRatio(darkVars[fg], darkVars[bg]);
      expect(ratio, `Dark contrast ${fg} on ${bg}`).toBeGreaterThanOrEqual(4.5);
    }
  });

  it("renders Badge semantic variants with paired surface/text tokens and forced-colors border", () => {
    const { rerender } = render(<Badge variant="success">Healthy</Badge>);
    expect(screen.getByText("Healthy").className).toContain("text-status-success");
    expect(screen.getByText("Healthy").className).toContain("bg-status-success-surface");
    expect(screen.getByText("Healthy").className).toContain("forced-colors:border-[CanvasText]");

    rerender(<Badge variant="warning">Degraded</Badge>);
    expect(screen.getByText("Degraded").className).toContain("text-status-warning");

    rerender(<Badge variant="danger">Failed</Badge>);
    expect(screen.getByText("Failed").className).toContain("text-status-danger");

    rerender(<Badge variant="info">Info</Badge>);
    expect(screen.getByText("Info").className).toContain("text-status-info");
  });

  it("renders ProviderHealthBadge and FailoverPriorityBadge with semantic tokens", () => {
    render(
      <div>
        <ProviderHealthBadge consecutiveFailures={0} />
        <FailoverPriorityBadge priority={1} />
      </div>,
    );

    const priorityEl = screen.getByText("P1");
    expect(priorityEl.className).toContain("text-status-success");
    expect(priorityEl.className).not.toContain("text-emerald-400");
  });

  it("maps session roles to semantic tokens without raw pastel Tailwind classes", () => {
    for (const role of ["assistant", "user", "system", "tool", "thinking"]) {
      const tone = getRoleTone(role);
      expect(tone).not.toMatch(/text-(purple|amber|green|blue)-[45]00/);
    }
    expect(getRoleTone("tool")).toContain("text-role-tool");
    expect(getRoleTone("assistant")).toContain("text-status-info");
    expect(getRoleTone("user")).toContain("text-status-success");
    expect(getRoleTone("system")).toContain("text-status-warning");
  });

  it('provides a 24px minimum target size for Button size="xs"', () => {
    render(<Button size="xs">Compact Action</Button>);
    const btn = screen.getByRole("button", { name: "Compact Action" });
    expect(btn.className).toContain("min-h-6");
    expect(btn.className).toContain("min-w-6");
  });

  it("ensures --ring meets >= 3:1 non-text contrast against light and dark surfaces and global focus-visible uses outline-ring", () => {
    for (const surface of [
      "--background",
      "--card",
      "--muted",
      "--popover",
      "--accent",
    ]) {
      expect(
        contrastRatio(lightVars["--ring"], lightVars[surface]),
        `Light --ring on ${surface}`,
      ).toBeGreaterThanOrEqual(3);
      expect(
        contrastRatio(darkVars["--ring"], darkVars[surface]),
        `Dark --ring on ${surface}`,
      ).toBeGreaterThanOrEqual(3);
    }

    for (const surface of ["--background", "--card"]) {
      expect(
        contrastRatio(lightVars["--status-success"], lightVars[surface]),
        `Light --status-success on ${surface}`,
      ).toBeGreaterThanOrEqual(3);
      expect(
        contrastRatio(darkVars["--status-success"], darkVars[surface]),
        `Dark --status-success on ${surface}`,
      ).toBeGreaterThanOrEqual(3);
    }

    expect(
      contrastRatio(lightVars["--primary-foreground"], lightVars["--primary"]),
      "Light --primary-foreground on --primary",
    ).toBeGreaterThanOrEqual(4.5);
    expect(
      contrastRatio(darkVars["--primary-foreground"], darkVars["--primary"]),
      "Dark --primary-foreground on --primary",
    ).toBeGreaterThanOrEqual(4.5);

    expect(css).toMatch(/\*:\s*focus-visible\s*\{[^}]*outline-ring/s);
    expect(css).not.toMatch(/\*:\s*focus-visible\s*\{[^}]*outline-blue-500/s);
  });

  it("maps Sonner richColors CSS variables to semantic status tokens and enforces focus-visible rings", () => {
    expect(css).toContain(
      '[data-sonner-toaster][data-sonner-theme="light"]',
    );
    expect(css).toContain(
      '[data-sonner-toaster][data-sonner-theme="dark"]',
    );
    expect(css).toContain("--success-bg: hsl(var(--status-success-surface));");
    expect(css).toContain("--success-text: hsl(var(--status-success));");
    expect(css).toContain("--error-bg: hsl(var(--status-danger-surface));");
    expect(css).toContain("--error-text: hsl(var(--status-danger));");
    expect(css).toContain("--warning-bg: hsl(var(--status-warning-surface));");
    expect(css).toContain("--warning-text: hsl(var(--status-warning));");
    expect(css).toContain("--info-bg: hsl(var(--status-info-surface));");
    expect(css).toContain("--info-text: hsl(var(--status-info));");
    expect(css).toContain("[data-sonner-toast]:focus-visible");

    const sonnerSource = fs.readFileSync(
      path.resolve(process.cwd(), "src/components/ui/sonner.tsx"),
      "utf8",
    );
    expect(sonnerSource).toContain("focus-ring");
  });

  it("defines .menu-item-focus-ring and applies it to dropdown, select, and command items", () => {
    expect(css).toContain(".menu-item-focus-ring");
    for (const rel of [
      "src/components/ui/dropdown-menu.tsx",
      "src/components/ui/select.tsx",
      "src/components/ui/command.tsx",
    ]) {
      const source = fs.readFileSync(path.resolve(process.cwd(), rel), "utf8");
      expect(source, `${rel} should use menu-item-focus-ring`).toContain(
        "menu-item-focus-ring",
      );
    }
  });

  it("styles CodeMirror .cm-placeholder with semantic muted-foreground token", () => {
    for (const rel of [
      "src/components/JsonEditor.tsx",
      "src/components/MarkdownEditor.tsx",
    ]) {
      const source = fs.readFileSync(path.resolve(process.cwd(), rel), "utf8");
      expect(source, `${rel} should style .cm-placeholder`).toContain(
        '".cm-placeholder"',
      );
      expect(source, `${rel} should use hsl(var(--muted-foreground))`).toContain(
        "hsl(var(--muted-foreground))",
      );
    }
  });

  it("prevents regression to raw low-contrast Tailwind status classes or dimmed muted text in audited components", () => {
    const auditedFiles = [
      "src/components/SubscriptionQuotaFooter.tsx",
      "src/components/settings/ImportExportSection.tsx",
      "src/components/providers/forms/EndpointSpeedTest.tsx",
      "src/components/mcp/McpWizardModal.tsx",
      "src/components/mcp/UnifiedMcpPanel.tsx",
      "src/components/UsageScriptModal.tsx",
      "src/components/settings/WebdavSyncSection.tsx",
      "src/components/providers/forms/CopilotAuthSection.tsx",
      "src/components/providers/ProviderActions.tsx",
      "src/components/usage/UsageMetadataDisplay.tsx",
    ];
    const bannedPattern =
      /\b(text-emerald-600|text-amber-500|text-red-500|bg-emerald-500|text-muted-foreground\/(?:50|60|70))\b/;

    for (const rel of auditedFiles) {
      const source = fs.readFileSync(path.resolve(process.cwd(), rel), "utf8");
      expect(source, `${rel} contains banned low-contrast class`).not.toMatch(
        bannedPattern,
      );
    }
  });

  it("renders default Button variant with semantic primary tokens without dark:bg-blue-600 override", () => {
    render(<Button>Primary Action</Button>);
    const btn = screen.getByRole("button", { name: "Primary Action" });
    expect(btn.className).toContain("bg-primary");
    expect(btn.className).toContain("text-primary-foreground");
    expect(btn.className).not.toContain("dark:bg-blue-600");
    expect(btn.className).not.toContain("bg-blue-500");
  });
});
