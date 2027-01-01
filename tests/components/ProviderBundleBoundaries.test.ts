import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

function readSource(relativePath: string): string {
  return fs.readFileSync(path.resolve(process.cwd(), relativePath), "utf8");
}

function getStaticValueImports(source: string): string[] {
  const imports: string[] = [];
  const regex = /^\s*import\s+(?!type\b)[\s\S]*?\s+from\s+["']([^"']+)["'];?/gm;
  let match: RegExpExecArray | null;
  while ((match = regex.exec(source)) !== null) {
    imports.push(match[1]);
  }
  return imports;
}

describe("Bundle boundary & lazy-loading regressions", () => {
  it("keeps CodeMirror out of JsonEditor.tsx static imports", () => {
    const imports = getStaticValueImports(readSource("src/components/JsonEditor.tsx"));
    expect(imports.filter((m) => m.includes("codemirror"))).toEqual([]);
  });

  it("keeps preset catalogs and app forms out of ProviderForm, AddProviderDialog, and useProviderCategory static imports", () => {
    const presetModules = [
      "claudeProviderPresets",
      "codexProviderPresets",
      "geminiProviderPresets",
      "opencodeProviderPresets",
      "openclawProviderPresets",
      "hermesProviderPresets",
      "claudeDesktopProviderPresets",
    ];

    for (const file of [
      "src/components/providers/AddProviderDialog.tsx",
      "src/components/providers/forms/ProviderForm.tsx",
      "src/components/providers/forms/hooks/useProviderCategory.ts",
    ]) {
      const imports = getStaticValueImports(readSource(file));
      const leakedPresets = imports.filter((spec) =>
        presetModules.some((preset) => spec.includes(preset)),
      );
      expect(leakedPresets, `${file} statically imports preset catalog(s)`).toEqual([]);
    }

    const addDialogImports = getStaticValueImports(
      readSource("src/components/providers/AddProviderDialog.tsx"),
    );
    expect(
      addDialogImports.filter((s) => s.includes("UniversalProvider")),
    ).toEqual([]);
  });

  it("keeps en.json, extracted icons, hermesProviderPresets, and DeepLinkImportDialog out of entry static imports", () => {
    const appImports = getStaticValueImports(readSource("src/App.tsx"));
    expect(appImports.filter((s) => s.includes("DeepLinkImportDialog"))).toEqual([]);

    const i18nImports = getStaticValueImports(readSource("src/i18n/index.ts"));
    expect(i18nImports.filter((s) => s.includes("en.json"))).toEqual([]);

    const iconImports = getStaticValueImports(readSource("src/components/ProviderIcon.tsx"));
    expect(iconImports.filter((s) => s.includes("icons/extracted"))).toEqual([]);

    const cardImports = getStaticValueImports(
      readSource("src/components/providers/ProviderCard.tsx"),
    );
    expect(cardImports.filter((s) => s.includes("hermesProviderPresets"))).toEqual([]);
  });

  it("verifies built production chunks when dist/assets is present", () => {
    const assetsDir = path.resolve(process.cwd(), "dist/assets");
    if (!fs.existsSync(assetsDir)) {
      return;
    }

    const files = fs.readdirSync(assetsDir);
    const addDialogChunk = files.find((f) => /^AddProviderDialog-.*\.js$/.test(f));
    const editDialogChunk = files.find((f) => /^EditProviderDialog-.*\.js$/.test(f));

    for (const chunkName of [addDialogChunk, editDialogChunk]) {
      if (!chunkName) continue;
      const content = fs.readFileSync(path.join(assetsDir, chunkName), "utf8");
      const staticImports = Array.from(
        content.matchAll(/import\s*\{[^}]*\}\s*from\s*["']\.\/([^"']+)["']/g),
        (m) => m[1],
      );
      expect(
        staticImports.filter((f) => f.startsWith("vendor-codemirror")),
        `${chunkName} must not statically import vendor-codemirror`,
      ).toEqual([]);
      expect(
        staticImports.filter((f) => /ProviderPresets-/.test(f)),
        `${chunkName} must not statically import preset catalog chunks`,
      ).toEqual([]);
    }
  });
});
