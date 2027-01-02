import fs from "node:fs";
import path from "node:path";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { Select, SelectTrigger, SelectValue } from "@/components/ui/select";
import { ComboboxTrigger } from "@/components/ui/combobox-trigger";
import { ListItemRow } from "@/components/common/ListItemRow";

function getStaticClassName(attrs: ts.JsxAttributes): string {
  for (const prop of attrs.properties) {
    if (ts.isJsxAttribute(prop) && prop.name.getText() === "className") {
      if (prop.initializer && ts.isStringLiteral(prop.initializer)) {
        return prop.initializer.text;
      }
      if (prop.initializer && ts.isJsxExpression(prop.initializer)) {
        return prop.initializer.expression?.getText() ?? "";
      }
    }
  }
  return "";
}

describe("WCAG 2.2 reflow primitives and 24px target size guards", () => {
  it("keeps SelectTrigger, ComboboxTrigger, and ListItemRow reflow-safe at 320px", () => {
    const selectSource = fs.readFileSync(
      path.resolve(process.cwd(), "src/components/ui/select.tsx"),
      "utf8",
    );
    expect(selectSource).toContain("min-h-9 h-auto");
    expect(selectSource).toContain("whitespace-normal");
    expect(selectSource).not.toContain("h-9 w-full");
    expect(selectSource).not.toContain("whitespace-nowrap");

    const comboboxSource = fs.readFileSync(
      path.resolve(process.cwd(), "src/components/ui/combobox-trigger.tsx"),
      "utf8",
    );
    expect(comboboxSource).toContain("min-h-9 h-auto");
    expect(comboboxSource).toContain("whitespace-normal");
    expect(comboboxSource).not.toContain("h-9 w-full");
    expect(comboboxSource).not.toContain("whitespace-nowrap");

    const listItemSource = fs.readFileSync(
      path.resolve(process.cwd(), "src/components/common/ListItemRow.tsx"),
      "utf8",
    );
    expect(listItemSource).toContain("flex-wrap");
  });

  it("renders SelectTrigger, ComboboxTrigger, and ListItemRow with reflow-safe classes", () => {
    const { container } = render(
      <div>
        <Select defaultValue="a">
          <SelectTrigger aria-label="Test select">
            <SelectValue placeholder="Choose" />
          </SelectTrigger>
        </Select>
        <ComboboxTrigger
          aria-label="Test combobox"
          aria-controls="test-listbox"
          aria-expanded={false}
        >
          <span>Very long option label that should wrap cleanly</span>
        </ComboboxTrigger>
        <ListItemRow>
          <span>Row item</span>
        </ListItemRow>
      </div>,
    );

    const comboboxes = screen.getAllByRole("combobox");
    expect(comboboxes).toHaveLength(2);
    for (const el of comboboxes) {
      expect(el.className).toContain("min-h-9");
      expect(el.className).toContain("h-auto");
      expect(el.className).toContain("whitespace-normal");
    }

    const row = container.querySelector(".flex-wrap");
    expect(row).not.toBeNull();
  });

  it("ensures raw <button> elements in audited components meet 24px minimum target sizing", () => {
    const auditedFiles = [
      "src/components/UsageScriptModal.tsx",
      "src/components/mcp/McpFormModal.tsx",
      "src/components/providers/ProviderCard.tsx",
      "src/components/providers/forms/CodexConfigSections.tsx",
      "src/components/providers/forms/GeminiConfigSections.tsx",
      "src/components/sessions/SessionMessageItem.tsx",
      "src/components/settings/AboutSection.tsx",
      "src/components/usage/UsageDateRangePicker.tsx",
      "src/components/workspace/DailyMemoryPanel.tsx",
      "src/components/workspace/WorkspaceFilesPanel.tsx",
    ];

    const targetSizePattern =
      /\b(hit-target-24|target-min-24|min-h-(?:6|7|8|9|10|11|12|\[24px\])|h-(?:6|7|8|9|10|11|12|full)|size-(?:6|7|8|9|10)|py-(?:1\.5|2|2\.5|3|4)|p-(?:2|2\.5|3|4))\b/;

    const violations: string[] = [];

    for (const relPath of auditedFiles) {
      const fullPath = path.resolve(process.cwd(), relPath);
      const source = fs.readFileSync(fullPath, "utf8");
      const sf = ts.createSourceFile(
        fullPath,
        source,
        ts.ScriptTarget.Latest,
        true,
        ts.ScriptKind.TSX,
      );

      const visit = (node: ts.Node) => {
        if (
          (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) &&
          node.tagName.getText(sf) === "button"
        ) {
          const className = getStaticClassName(node.attributes);
          if (!targetSizePattern.test(className)) {
            const { line } = sf.getLineAndCharacterOfPosition(node.getStart(sf));
            violations.push(
              `${relPath}:${line + 1} raw <button> missing 24px target sizing (className=${JSON.stringify(className)})`,
            );
          }
        }
        ts.forEachChild(node, visit);
      };
      visit(sf);
    }

    expect(violations).toEqual([]);
  });
});
