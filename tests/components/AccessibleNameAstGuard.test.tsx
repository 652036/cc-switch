import fs from "node:fs";
import path from "node:path";
import ts from "typescript";
import { FormProvider, useForm } from "react-hook-form";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { LocalProxyRequestOverridesField } from "@/components/providers/forms/LocalProxyRequestOverridesField";
import { PricingConfigPanel } from "@/components/usage/PricingConfigPanel";

vi.mock("@/lib/query/usage", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/query/usage")>();
  return {
    ...actual,
    useModelPricing: () => ({
      data: [],
      isLoading: false,
    }),
    useUpdateModelPricing: () => ({
      mutateAsync: vi.fn(),
      isPending: false,
    }),
    useDeleteModelPricing: () => ({
      mutateAsync: vi.fn(),
      isPending: false,
    }),
    useSyncPricingFromModelsDev: () => ({
      mutateAsync: vi.fn(),
      isPending: false,
    }),
  };
});

vi.mock("@/lib/api/usage", () => ({
  usageApi: {
    getModelsDevSyncConfig: vi.fn().mockResolvedValue({
      config: {
        autoSyncEnabled: false,
        includeCommonModels: true,
        selectedModelKeys: [],
        excludedCommonModelKeys: [],
        lastSyncAt: null,
      },
      localFilePath: "",
      localFileExists: false,
    }),
    saveModelsDevSyncConfig: vi.fn().mockResolvedValue(undefined),
  },
}));

vi.mock("@/lib/api/proxy", () => ({
  proxyApi: {
    getDefaultCostMultiplier: vi.fn().mockResolvedValue("1"),
    setDefaultCostMultiplier: vi.fn().mockResolvedValue(undefined),
    getPricingModelSource: vi.fn().mockResolvedValue("response"),
    setPricingModelSource: vi.fn().mockResolvedValue(undefined),
  },
}));

function walkTsxFiles(dir: string): string[] {
  const results: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkTsxFiles(full));
    } else if (entry.name.endsWith(".tsx")) {
      results.push(full);
    }
  }
  return results;
}

function getJsxAttr(
  attrs: ts.JsxAttributes,
  name: string,
): ts.JsxAttribute | undefined {
  for (const prop of attrs.properties) {
    if (ts.isJsxAttribute(prop) && prop.name.getText() === name) {
      return prop;
    }
  }
  return undefined;
}

function getJsxTagName(
  node: ts.JsxOpeningElement | ts.JsxSelfClosingElement,
): string {
  return node.tagName.getText();
}

function hasAncestorTag(node: ts.Node, tags: Set<string>): boolean {
  let cur: ts.Node | undefined = node.parent;
  while (cur) {
    if (ts.isJsxElement(cur)) {
      const name = getJsxTagName(cur.openingElement);
      if (tags.has(name)) return true;
    }
    cur = cur.parent;
  }
  return false;
}

describe("Accessible name AST regression guard & scoped table primitives", () => {
  describe("TypeScript AST guard across src/components/**/*.tsx", () => {
    const componentsRoot = path.resolve(process.cwd(), "src/components");
    const files = walkTsxFiles(componentsRoot);

    it("has zero unlabeled Input/Textarea/Switch/ImeSafeInput/DeferredKeyInput/ComboboxTrigger/role=combobox elements", () => {
      const violations: string[] = [];
      const guardedControlTags = new Set([
        "Input",
        "Textarea",
        "Switch",
        "ImeSafeInput",
        "DeferredKeyInput",
        "ComboboxTrigger",
      ]);

      for (const file of files) {
        const relPath = path.relative(process.cwd(), file).replace(/\\/g, "/");
        const isUiPrimitive = relPath.startsWith("src/components/ui/");
        const source = fs.readFileSync(file, "utf8");
        const sf = ts.createSourceFile(
          file,
          source,
          ts.ScriptTarget.Latest,
          true,
          ts.ScriptKind.TSX,
        );

        const labelHtmlFors = new Set<string>();
        const collectLabels = (node: ts.Node) => {
          if (
            ts.isJsxOpeningElement(node) ||
            ts.isJsxSelfClosingElement(node)
          ) {
            const tag = getJsxTagName(node);
            if (tag === "Label" || tag === "label" || tag === "FormLabel") {
              const htmlFor = getJsxAttr(node.attributes, "htmlFor");
              if (htmlFor?.initializer) {
                if (ts.isStringLiteral(htmlFor.initializer)) {
                  labelHtmlFors.add(htmlFor.initializer.text);
                } else if (ts.isJsxExpression(htmlFor.initializer)) {
                  labelHtmlFors.add(
                    htmlFor.initializer.expression?.getText(sf) ?? "",
                  );
                }
              }
            }
          }
          ts.forEachChild(node, collectLabels);
        };
        collectLabels(sf);

        const visit = (node: ts.Node) => {
          if (
            ts.isJsxSelfClosingElement(node) ||
            ts.isJsxOpeningElement(node)
          ) {
            const tag = getJsxTagName(node);
            const attrs = node.attributes;
            const roleAttr = getJsxAttr(attrs, "role");
            const isComboboxRole =
              roleAttr?.initializer &&
              ts.isStringLiteral(roleAttr.initializer) &&
              roleAttr.initializer.text === "combobox";
            const isCombobox = tag === "ComboboxTrigger" || isComboboxRole;

            if (guardedControlTags.has(tag) || isComboboxRole) {
              const typeAttr = getJsxAttr(attrs, "type");
              if (
                typeAttr?.initializer &&
                ts.isStringLiteral(typeAttr.initializer) &&
                typeAttr.initializer.text === "hidden"
              ) {
                return;
              }

              const hasAria =
                Boolean(getJsxAttr(attrs, "aria-label")) ||
                Boolean(getJsxAttr(attrs, "aria-labelledby"));
              const insideWrapper = hasAncestorTag(
                node,
                new Set(["FormControl", "FormFieldRow", "label", "Label"]),
              );
              const idAttr = getJsxAttr(attrs, "id");
              let idMatchesLabel = false;
              if (idAttr?.initializer) {
                const idVal = ts.isStringLiteral(idAttr.initializer)
                  ? idAttr.initializer.text
                  : ts.isJsxExpression(idAttr.initializer)
                    ? (idAttr.initializer.expression?.getText(sf) ?? "")
                    : "";
                if (idVal && labelHtmlFors.has(idVal)) {
                  idMatchesLabel = true;
                }
              }

              // Exempt spread props ONLY inside reusable src/components/ui/ primitives
              const hasSpread =
                isUiPrimitive &&
                attrs.properties.some((p) => ts.isJsxSpreadAttribute(p));

              if (!hasAria && !insideWrapper && !idMatchesLabel && !hasSpread) {
                const { line } = sf.getLineAndCharacterOfPosition(
                  node.getStart(sf),
                );
                violations.push(`${relPath}:${line + 1} <${tag}> missing accessible name`);
              }

              if (
                isCombobox &&
                !isUiPrimitive &&
                !getJsxAttr(attrs, "aria-controls")
              ) {
                const { line } = sf.getLineAndCharacterOfPosition(
                  node.getStart(sf),
                );
                violations.push(
                  `${relPath}:${line + 1} <${tag}> missing aria-controls`,
                );
              }
            }
          }
          ts.forEachChild(node, visit);
        };
        visit(sf);
      }

      expect(violations).toEqual([]);
    });

    it("has zero raw unscoped <th> elements", () => {
      const violations: string[] = [];

      for (const file of files) {
        if (file.endsWith(path.join("ui", "table.tsx"))) continue;
        const source = fs.readFileSync(file, "utf8");
        const sf = ts.createSourceFile(
          file,
          source,
          ts.ScriptTarget.Latest,
          true,
          ts.ScriptKind.TSX,
        );

        const visit = (node: ts.Node) => {
          if (
            ts.isJsxOpeningElement(node) ||
            ts.isJsxSelfClosingElement(node)
          ) {
            if (
              getJsxTagName(node) === "th" &&
              !getJsxAttr(node.attributes, "scope")
            ) {
              const { line } = sf.getLineAndCharacterOfPosition(
                node.getStart(sf),
              );
              violations.push(
                `${path.relative(process.cwd(), file)}:${line + 1} <th>`,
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

  describe("TableHead default scope", () => {
    it('defaults to scope="col" and preserves explicit scope="row"', () => {
      render(
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Name</TableHead>
              <TableHead>Value</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow>
              <TableHead scope="row">Claude</TableHead>
              <TableCell>1.0</TableCell>
            </TableRow>
          </TableBody>
        </Table>,
      );

      expect(
        screen.getByRole("columnheader", { name: "Name" }),
      ).toHaveAttribute("scope", "col");
      expect(screen.getByRole("rowheader", { name: "Claude" })).toHaveAttribute(
        "scope",
        "row",
      );
    });
  });

  describe("LocalProxyRequestOverridesField", () => {
    it("wires aria-describedby, aria-invalid, and role=alert on invalid JSON", () => {
      function Harness() {
        const methods = useForm();
        return (
          <FormProvider {...methods}>
            <LocalProxyRequestOverridesField
              headersJson="{invalid"
              bodyJson="{}"
              onHeadersJsonChange={vi.fn()}
              onBodyJsonChange={vi.fn()}
            />
          </FormProvider>
        );
      }

      render(<Harness />);

      const textboxes = screen.getAllByRole("textbox");
      expect(textboxes).toHaveLength(2);

      const headerInput = textboxes[0];
      expect(headerInput).toHaveAccessibleName();
      expect(headerInput).toHaveAttribute("aria-invalid", "true");
      const describedBy = headerInput.getAttribute("aria-describedby");
      expect(describedBy).toBeTruthy();

      const alert = screen.getByRole("alert");
      expect(alert).toHaveAttribute("id", describedBy!);
    });
  });

  describe("PricingConfigPanel", () => {
    it("renders scoped column/row headers and labeled multiplier inputs", async () => {
      const queryClient = new QueryClient({
        defaultOptions: { queries: { retry: false } },
      });
      render(
        <QueryClientProvider client={queryClient}>
          <PricingConfigPanel />
        </QueryClientProvider>,
      );

      const tables = await screen.findAllByRole("table");
      expect(tables.length).toBeGreaterThan(0);

      const multiplierTable = tables[0];
      const colHeaders = within(multiplierTable).getAllByRole("columnheader");
      expect(colHeaders.length).toBeGreaterThan(0);
      for (const th of colHeaders) {
        expect(th).toHaveAttribute("scope", "col");
      }

      const rowHeaders = within(multiplierTable).getAllByRole("rowheader");
      expect(rowHeaders.length).toBeGreaterThan(0);
      for (const th of rowHeaders) {
        expect(th).toHaveAttribute("scope", "row");
      }

      const inputs = within(multiplierTable).getAllByRole("spinbutton");
      expect(inputs.length).toBeGreaterThan(0);
      for (const input of inputs) {
        expect(input).toHaveAccessibleName();
      }
    });
  });
});
