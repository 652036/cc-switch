import fs from "node:fs";
import path from "node:path";
import { describe, it, expect } from "vitest";

const ROOT = path.resolve(__dirname, "../..");

describe("Frontend cold-startup bundle splitting", () => {
  it("keeps heavy views, modals, Prettier, Recharts, and non-English locales lazy in source", () => {
    const appSource = fs.readFileSync(path.join(ROOT, "src/App.tsx"), "utf8");
    const i18nSource = fs.readFileSync(
      path.join(ROOT, "src/i18n/index.ts"),
      "utf8",
    );
    const usageModalSource = fs.readFileSync(
      path.join(ROOT, "src/components/UsageScriptModal.tsx"),
      "utf8",
    );
    const settingsSource = fs.readFileSync(
      path.join(ROOT, "src/components/settings/SettingsPage.tsx"),
      "utf8",
    );

    // Secondary views and heavy modals must be React.lazy in App.tsx
    expect(appSource).toMatch(/const SettingsPage = lazy\(/);
    expect(appSource).toMatch(/const SessionManagerPage = lazy\(/);
    expect(appSource).toMatch(/const AddProviderDialog = lazy\(/);
    expect(appSource).toMatch(/const EditProviderDialog = lazy\(/);
    expect(appSource).toMatch(/const UsageScriptModal = lazy\(/);
    expect(appSource).not.toMatch(
      /import\s+\{[^}]*SkillsPage[^}]*\}\s+from\s+["']@\/components\/skills\/SkillsPage["']/,
    );

    // Prettier must be dynamically imported, never statically imported
    expect(usageModalSource).not.toMatch(/from\s+["']prettier\//);
    expect(usageModalSource).toMatch(/import\(["']prettier\/standalone["']\)/);

    // UsageDashboard (Recharts) must be lazy inside SettingsPage
    expect(settingsSource).toMatch(/const UsageDashboard = lazy\(/);

    // Non-English locales must be dynamically imported in i18n/index.ts
    expect(i18nSource).not.toMatch(/import\s+ja\s+from/);
    expect(i18nSource).not.toMatch(/import\s+zh\s+from/);
    expect(i18nSource).not.toMatch(/import\s+zhTW\s+from/);
    expect(i18nSource).toMatch(/import\(["']\.\/locales\/zh\.json["']\)/);
    expect(i18nSource).toMatch(/import\(["']\.\/locales\/zh-TW\.json["']\)/);
    expect(i18nSource).toMatch(/import\(["']\.\/locales\/ja\.json["']\)/);
  });

  it("keeps entry bundle under 2,000 kB and excludes heavy lazy chunks from initial preload when dist exists", () => {
    const distHtmlPath = path.join(ROOT, "dist/index.html");
    if (!fs.existsSync(distHtmlPath)) {
      return;
    }

    const html = fs.readFileSync(distHtmlPath, "utf8");
    const entryMatch = html.match(/src="\.\/assets\/(index-[^"]+\.js)"/);
    expect(entryMatch).not.toBeNull();
    const entryFile = entryMatch![1];
    const entryPath = path.join(ROOT, "dist/assets", entryFile);
    const entryStat = fs.statSync(entryPath);

    // Entry JS chunk must be well below 2,000 kB (baseline was 4,572 kB)
    expect(entryStat.size).toBeLessThan(2_000 * 1024);

    // Lazy heavy vendor chunks and non-English locales must NOT be eagerly preloaded by index.html
    expect(html).not.toContain("vendor-codemirror");
    expect(html).not.toContain("vendor-recharts");
    expect(html).not.toContain("vendor-prettier");
    expect(html).not.toMatch(/assets\/(?:ja|zh|zh-TW)-[A-Za-z0-9_-]+\.js/);

    // Verify the emitted dist/assets directory contains separate async chunks
    const assetFiles = fs.readdirSync(path.join(ROOT, "dist/assets"));
    expect(assetFiles.some((f) => f.startsWith("vendor-codemirror-"))).toBe(true);
    expect(assetFiles.some((f) => f.startsWith("vendor-recharts-"))).toBe(true);
    expect(assetFiles.some((f) => f.startsWith("vendor-prettier-"))).toBe(true);
    expect(assetFiles.some((f) => /^ja-[A-Za-z0-9_-]+\.js$/.test(f))).toBe(true);
    expect(assetFiles.some((f) => /^zh-[A-Za-z0-9_-]+\.js$/.test(f))).toBe(true);
    expect(assetFiles.some((f) => /^zh-TW-[A-Za-z0-9_-]+\.js$/.test(f))).toBe(true);

    // Verify entry bundle itself does not inline FlexSearch, CodeMirror, Recharts, or Prettier
    const entryContent = fs.readFileSync(entryPath, "utf8");
    expect(entryContent).not.toContain("prettier/standalone");
    expect(entryContent).not.toContain("recharts");
    expect(entryContent).not.toContain("@codemirror");
  });
});
