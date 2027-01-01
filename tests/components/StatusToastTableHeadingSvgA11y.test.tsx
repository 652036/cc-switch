import fs from "node:fs";
import path from "node:path";
import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";

vi.mock("@/lib/updater", () => ({
  APP_UPDATES_ENABLED: true,
}));
import { LoadingStatus, StatusRegion } from "@/components/ui/status-region";
import { CardTitle } from "@/components/ui/card";
import { ProviderIcon } from "@/components/ProviderIcon";
import { scopeSvgIds } from "@/icons/extracted";
import { DatabaseUpgrade } from "@/components/DatabaseUpgrade";

function walkSourceFiles(dir: string): string[] {
  const results: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkSourceFiles(full));
    } else if (/\.(ts|tsx)$/.test(entry.name)) {
      results.push(full);
    }
  }
  return results;
}

describe("Shared status region, persistent toasts, named tables, heading hierarchy & unique SVG IDs", () => {
  it("renders LoadingStatus with role='status', aria-busy='true', sr-only label, and decorative spinner", () => {
    const { container } = render(<LoadingStatus />);
    const status = screen.getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("aria-busy", "true");
    expect(status.textContent?.trim().length).toBeGreaterThan(0);

    const svg = container.querySelector("svg");
    expect(svg).toHaveAttribute("aria-hidden", "true");
  });

  it("renders StatusRegion with alert role for assertive politeness", () => {
    render(<StatusRegion politeness="assertive">Upgrade failed</StatusRegion>);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveAttribute("aria-live", "assertive");
    expect(alert).toHaveTextContent("Upgrade failed");
  });

  it("supports configurable heading levels on CardTitle", () => {
    render(
      <div>
        <CardTitle as="h2">Section Heading</CardTitle>
        <CardTitle>Default H3 Heading</CardTitle>
      </div>,
    );
    expect(
      screen.getByRole("heading", { level: 2, name: "Section Heading" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { level: 3, name: "Default H3 Heading" }),
    ).toBeInTheDocument();
  });

  it("renders DatabaseUpgrade inside a <main> landmark with status semantics", () => {
    render(
      <DatabaseUpgrade
        payload={{
          path: "/tmp/cc-switch.db",
          db_version: 99,
          supported_version: 10,
        }}
      />,
    );

    expect(screen.getByRole("main")).toBeInTheDocument();
    expect(screen.getByRole("status")).toBeInTheDocument();
  });

  it("scopes SVG IDs uniquely across multiple ProviderIcon instances", async () => {
    const scoped = scopeSvgIds(
      '<svg><defs><linearGradient id="g1" /><clipPath id="c1" /></defs><g clip-path="url(#c1)" fill="url(#g1)"><use href="#g1" xlink:href="#c1" /></g></svg>',
      "pi-test",
    );
    expect(scoped).toContain('id="pi-test-g1"');
    expect(scoped).toContain('id="pi-test-c1"');
    expect(scoped).toContain('url(#pi-test-g1)');
    expect(scoped).toContain('url(#pi-test-c1)');
    expect(scoped).toContain('href="#pi-test-g1"');
    expect(scoped).toContain('xlink:href="#pi-test-c1"');

    const { container } = render(
      <div>
        <ProviderIcon icon="opencode" name="OpenCode 1" />
        <ProviderIcon icon="opencode" name="OpenCode 2" />
        <ProviderIcon icon="opencode" name="OpenCode 3" />
      </div>,
    );

    await waitFor(() => {
      const ids = Array.from(container.querySelectorAll("[id]")).map((el) =>
        el.getAttribute("id"),
      );
      expect(ids.length).toBeGreaterThan(0);
      expect(new Set(ids).size).toBe(ids.length);
    });
  });

  it("enforces 0 hardcoded numeric toast duration overrides across src/", () => {
    const srcDir = path.resolve(process.cwd(), "src");
    const violations: string[] = [];

    for (const file of walkSourceFiles(srcDir)) {
      const content = fs.readFileSync(file, "utf8");
      const toastCallRegex =
        /toast\.(?:success|error|warning|info|message)\s*\([\s\S]{0,400}?duration\s*:\s*\d+/g;
      if (toastCallRegex.test(content)) {
        violations.push(path.relative(process.cwd(), file));
      }
    }

    expect(violations).toEqual([]);
  });

  it("enforces 0 bare Loader2 Suspense fallbacks across src/", () => {
    const srcDir = path.resolve(process.cwd(), "src");
    const violations: string[] = [];

    for (const file of walkSourceFiles(srcDir)) {
      const content = fs.readFileSync(file, "utf8");
      if (/fallback=\{\s*<div[^>]*>\s*<Loader2/.test(content)) {
        violations.push(path.relative(process.cwd(), file));
      }
    }

    expect(violations).toEqual([]);
  });

  it("enforces that every <Table> usage in src/ has an accessible caption or label", () => {
    const srcDir = path.resolve(process.cwd(), "src");
    const violations: string[] = [];

    for (const file of walkSourceFiles(srcDir)) {
      if (file.endsWith(path.join("components", "ui", "table.tsx"))) continue;
      const content = fs.readFileSync(file, "utf8");
      const tableRegex = /<Table(?:\s[^>]*)?>([\s\S]{0,250})/g;
      let match: RegExpExecArray | null;
      while ((match = tableRegex.exec(content))) {
        const openTagAndStart = match[0];
        const hasAriaLabel =
          /aria-label=|aria-labelledby=/.test(openTagAndStart) ||
          /<TableCaption/.test(match[1]);
        if (!hasAriaLabel) {
          violations.push(path.relative(process.cwd(), file));
        }
      }
    }

    expect(violations).toEqual([]);
  });
});
