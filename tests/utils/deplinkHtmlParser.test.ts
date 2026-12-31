import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { describe, expect, it, vi } from "vitest";

interface DeplinkWindow extends Window {
  parseDeepLink: () => void;
  escapeHtml: (value: unknown) => string;
  HTMLElement: typeof HTMLElement;
  TextDecoder: typeof TextDecoder;
  TextEncoder: typeof TextEncoder;
}

interface JsdomInstance {
  window: DeplinkWindow;
}

interface JsdomConstructor {
  new (
    html: string,
    options?: {
      runScripts?: "dangerously" | "outside-only";
      url?: string;
      beforeParse?: (window: DeplinkWindow) => void;
    },
  ): JsdomInstance;
}

const require = createRequire(import.meta.url);
const { JSDOM } = require("jsdom") as { JSDOM: JsdomConstructor };

const deplinkHtmlPath = path.resolve(__dirname, "../../deplink.html");
const deplinkHtml = fs.readFileSync(deplinkHtmlPath, "utf8");

function createDeplinkDom() {
  const dom = new JSDOM(deplinkHtml, {
    runScripts: "dangerously",
    url: "https://example.test/deplink.html",
    beforeParse(window) {
      window.TextDecoder = TextDecoder;
      window.TextEncoder = TextEncoder;
    },
  });

  const win = dom.window;
  const alertSpy = vi.fn();
  win.alert = alertSpy;
  win.HTMLElement.prototype.scrollIntoView = vi.fn();

  return { dom, win, document: win.document, alertSpy };
}

function runParser(url: string) {
  const ctx = createDeplinkDom();
  const input = ctx.document.getElementById("parseUrl") as HTMLInputElement;
  input.value = url;
  ctx.win.parseDeepLink();
  return ctx;
}

describe("deplink.html parseDeepLink XSS hardening", () => {
  it("escapes crafted HTML payloads across basic info, URL params, Claude config, and usage script", () => {
    const namePayload = '<b data-xss-canary="1">name</b>';
    const endpointPayload = '<b data-xss-canary="2">ep</b>';
    const configPayload = '<b data-xss-canary="3">cfg</b>';
    const usageScriptPayload = '// <b data-xss-canary="4">usage</b>';
    const imgPayload =
      '<img data-xss-canary="5" src="x" onerror="window.__xss=true">';

    const testUrl =
      "ccswitch://v1/import?resource=" +
      encodeURIComponent('<b data-xss-canary="r">provider</b>') +
      "&app=claude" +
      "&name=" +
      encodeURIComponent(namePayload) +
      "&homepage=" +
      encodeURIComponent(imgPayload) +
      "&apiKey=" +
      encodeURIComponent('<b data-xss-canary="k">secret-key-123456</b>') +
      "&model=" +
      encodeURIComponent('<b data-xss-canary="m">claude-sonnet</b>') +
      "&notes=" +
      encodeURIComponent('<b data-xss-canary="n">note</b>') +
      "&endpoint=" +
      encodeURIComponent(endpointPayload) +
      "&haikuModel=" +
      encodeURIComponent('<b data-xss-canary="h">haiku</b>') +
      "&sonnetModel=" +
      encodeURIComponent('<b data-xss-canary="s">sonnet</b>') +
      "&opusModel=" +
      encodeURIComponent('<b data-xss-canary="o">opus</b>') +
      "&configFormat=" +
      encodeURIComponent('<b data-xss-canary="cf">json</b>') +
      "&config=" +
      encodeURIComponent(
        Buffer.from(
          JSON.stringify({
            env: {
              ANTHROPIC_MODEL: configPayload,
              '<b data-xss-canary="ek">KEY</b>':
                '<b data-xss-canary="ev">1234567890secret</b>',
            },
          }),
        ).toString("base64"),
      ) +
      "&usageEnabled=true" +
      "&usageBaseUrl=" +
      encodeURIComponent('<b data-xss-canary="ub">https://api.example</b>') +
      "&usageApiKey=" +
      encodeURIComponent('<b data-xss-canary="uk">usage-secret-key</b>') +
      "&usageAutoInterval=" +
      encodeURIComponent('<b data-xss-canary="ui">10</b>') +
      "&usageAccessToken=" +
      encodeURIComponent('<b data-xss-canary="ut">token-secret-value</b>') +
      "&usageUserId=" +
      encodeURIComponent('<b data-xss-canary="uu">user-1</b>') +
      "&usageScript=" +
      encodeURIComponent(Buffer.from(usageScriptPayload).toString("base64url"));

    const { document, alertSpy } = runParser(testUrl);

    expect(alertSpy).not.toHaveBeenCalled();
    expect(document.querySelectorAll("[data-xss-canary]")).toHaveLength(0);
    expect(
      document.querySelectorAll("#parseResult img, #parseResult script"),
    ).toHaveLength(0);

    const basicInfo =
      document.getElementById("parseBasicInfo")?.textContent ?? "";
    const urlParams =
      document.getElementById("parseUrlParams")?.textContent ?? "";
    const configContent =
      document.getElementById("parseConfigContent")?.textContent ?? "";

    expect(basicInfo).toContain(namePayload);
    expect(urlParams).toContain(endpointPayload);
    expect(urlParams).toContain(imgPayload);
    expect(configContent).toContain(configPayload);
    expect(configContent).toContain(usageScriptPayload);
  });

  it("escapes multi-endpoint lists, Codex auth/TOML, and Gemini configs", () => {
    const codexUrl =
      "ccswitch://v1/import?resource=provider&app=codex&name=Codex" +
      "&endpoint=" +
      encodeURIComponent(
        '<b data-xss-canary="ep1">https://a.example</b>,<b data-xss-canary="ep2">https://b.example</b>',
      ) +
      "&config=" +
      encodeURIComponent(
        Buffer.from(
          JSON.stringify({
            auth: {
              '<b data-xss-canary="ak">OPENAI_API_KEY</b>':
                '<b data-xss-canary="av">sk-1234567890</b>',
            },
            config: 'model = "<b data-xss-canary="toml">gpt-5</b>"',
          }),
        ).toString("base64"),
      );

    const codex = runParser(codexUrl);
    expect(codex.alertSpy).not.toHaveBeenCalled();
    expect(codex.document.querySelectorAll("[data-xss-canary]")).toHaveLength(
      0,
    );
    expect(
      codex.document.getElementById("parseUrlParams")?.textContent,
    ).toContain('<b data-xss-canary="ep1">https://a.example</b>');
    expect(
      codex.document.getElementById("parseConfigContent")?.textContent,
    ).toContain('<b data-xss-canary="toml">gpt-5</b>');

    const geminiUrl =
      "ccswitch://v1/import?resource=provider&app=gemini&name=Gemini" +
      "&config=" +
      encodeURIComponent(
        Buffer.from(
          JSON.stringify({
            '<b data-xss-canary="gk">GEMINI_API_KEY</b>':
              '<b data-xss-canary="gv">AIza1234567890</b>',
            GEMINI_MODEL: '<b data-xss-canary="gm">gemini-2.5-pro</b>',
          }),
        ).toString("base64"),
      );

    const gemini = runParser(geminiUrl);
    expect(gemini.alertSpy).not.toHaveBeenCalled();
    expect(gemini.document.querySelectorAll("[data-xss-canary]")).toHaveLength(
      0,
    );
    expect(
      gemini.document.getElementById("parseConfigContent")?.textContent,
    ).toContain('<b data-xss-canary="gm">gemini-2.5-pro</b>');
  });

  it("handles non-string config values and escapes JSON/script decode errors", () => {
    const nonStringUrl =
      "ccswitch://v1/import?resource=provider&app=claude&name=NonString" +
      "&config=" +
      encodeURIComponent(
        Buffer.from(
          JSON.stringify({
            env: {
              ANTHROPIC_API_KEY: 1234567890123,
              ANTHROPIC_AUTH_TOKEN: null,
              ENABLED: true,
              PORT: 8080,
            },
          }),
        ).toString("base64"),
      );

    const nonString = runParser(nonStringUrl);
    expect(nonString.alertSpy).not.toHaveBeenCalled();
    const nonStringText =
      nonString.document.getElementById("parseConfigContent")?.textContent ??
      "";
    expect(nonStringText).toContain("1234567890****");
    expect(nonStringText).toContain("true");
    expect(nonStringText).toContain("8080");

    // Malformed JSON containing HTML tags that JSON.parse echoes in SyntaxError.message
    const malformedJsonUrl =
      "ccswitch://v1/import?resource=provider&app=claude&name=BadJson" +
      "&config=" +
      encodeURIComponent(
        Buffer.from('<b data-xss-canary="err">bad</b>').toString("base64"),
      ) +
      "&usageScript=%%%invalid%%%";

    const bad = runParser(malformedJsonUrl);
    expect(bad.alertSpy).not.toHaveBeenCalled();
    expect(bad.document.querySelectorAll("[data-xss-canary]")).toHaveLength(0);
    const badText =
      bad.document.getElementById("parseConfigContent")?.textContent ?? "";
    expect(badText).toContain("配置文件解析失败");
    expect(badText).toContain("脚本解码失败");
  });

  it("preserves valid deep link parsing and API key masking behavior", () => {
    const validUrl =
      "ccswitch://v1/import?resource=provider&app=claude&name=Anthropic" +
      "&homepage=https://anthropic.com" +
      "&endpoint=https://api.anthropic.com" +
      "&apiKey=sk-ant-api03-secret-value" +
      "&model=claude-sonnet-4-5" +
      "&config=" +
      encodeURIComponent(
        Buffer.from(
          JSON.stringify({
            env: {
              ANTHROPIC_AUTH_TOKEN: "sk-ant-api03-secret-value",
              ANTHROPIC_BASE_URL: "https://api.anthropic.com",
            },
          }),
        ).toString("base64"),
      );

    const { document, alertSpy } = runParser(validUrl);
    expect(alertSpy).not.toHaveBeenCalled();

    const basicInfo =
      document.getElementById("parseBasicInfo")?.textContent ?? "";
    const urlParams =
      document.getElementById("parseUrlParams")?.textContent ?? "";
    const configContent =
      document.getElementById("parseConfigContent")?.textContent ?? "";

    expect(basicInfo).toContain("v1");
    expect(basicInfo).toContain("/import");
    expect(basicInfo).toContain("Anthropic");
    expect(urlParams).toContain("sk-ant-api****");
    expect(urlParams).not.toContain("sk-ant-api03-secret-value");
    expect(configContent).toContain("sk-ant-api****");
    expect(configContent).toContain("https://api.anthropic.com");
  });
});
