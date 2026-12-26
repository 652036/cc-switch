import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { FormProvider, useForm } from "react-hook-form";
import { describe, expect, it, vi } from "vitest";
import { Button } from "@/components/ui/button";
import { ComboboxTrigger } from "@/components/ui/combobox-trigger";
import { Command, CommandInput } from "@/components/ui/command";
import { Input } from "@/components/ui/input";
import { Select, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import PromptToggle from "@/components/prompts/PromptToggle";
import ApiKeyInput from "@/components/providers/forms/ApiKeyInput";
import McpWizardModal from "@/components/mcp/McpWizardModal";
import { OmoFormFields } from "@/components/providers/forms/OmoFormFields";
import { CodexFormFields } from "@/components/providers/forms/CodexFormFields";
import MarkdownEditor from "@/components/MarkdownEditor";
import { UsageDateRangePicker } from "@/components/usage/UsageDateRangePicker";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: { defaultValue?: string }) =>
      options?.defaultValue ?? key,
    i18n: { resolvedLanguage: "en", language: "en" },
  }),
}));

function expectSharedFocusRing(element: HTMLElement) {
  expect(element).toHaveClass("focus-ring");
  expect(element.className).not.toMatch(/\bring-0\b/);
  expect(element.className).not.toMatch(/\bfocus-visible:ring-0\b/);
  expect(element.className).not.toMatch(/\bfocus:ring-0\b/);
  expect(element.className).not.toMatch(/ring-(?:blue|emerald)-500\/20/);
}

describe("Shared two-color focus primitives", () => {
  it("applies shared focus-ring utility across base UI primitives", () => {
    render(
      <div>
        <Button>Action</Button>
        <Input aria-label="Text input" />
        <Textarea aria-label="Text area" />
        <Select>
          <SelectTrigger aria-label="Select option">
            <SelectValue placeholder="Choose" />
          </SelectTrigger>
        </Select>
        <Switch aria-label="Toggle switch" />
        <ComboboxTrigger
          aria-label="Combobox trigger"
          aria-controls="combobox-listbox"
        >
          Pick
        </ComboboxTrigger>
      </div>,
    );

    expectSharedFocusRing(screen.getByRole("button", { name: "Action" }));
    expectSharedFocusRing(screen.getByRole("textbox", { name: "Text input" }));
    expectSharedFocusRing(screen.getByRole("textbox", { name: "Text area" }));
    expectSharedFocusRing(
      screen.getByRole("combobox", { name: "Select option" }),
    );
    expectSharedFocusRing(
      screen.getByRole("switch", { name: "Toggle switch" }),
    );
    expectSharedFocusRing(
      screen.getByRole("combobox", { name: "Combobox trigger" }),
    );
  });

  it("restores visible focus-within ring on CommandInput without ring-0 suppression", () => {
    const { container } = render(
      <Command>
        <CommandInput placeholder="Search commands..." />
      </Command>,
    );

    const wrapper = container.querySelector("[cmdk-input-wrapper]");
    expect(wrapper).toBeTruthy();
    expect(wrapper).toHaveClass(
      "focus-within:ring-2",
      "focus-within:ring-ring",
      "focus-within:ring-inset",
    );
    expect(wrapper?.className).not.toMatch(/\bfocus-within:ring-0\b/);

    const input = screen.getByPlaceholderText("Search commands...");
    expect(input.className).not.toMatch(/\bring-0\b/);
    expect(input.className).not.toMatch(/\bfocus-visible:ring-0\b/);
  });

  it("consolidates PromptToggle onto shared Radix Switch", () => {
    const onChange = vi.fn();
    render(
      <PromptToggle
        enabled={false}
        onChange={onChange}
        aria-label="Enable prompt"
      />,
    );

    const toggle = screen.getByRole("switch", { name: "Enable prompt" });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expectSharedFocusRing(toggle);

    fireEvent.click(toggle);
    expect(onChange).toHaveBeenCalledWith(true);
  });

  it("consolidates ApiKeyInput onto shared Input with visible focus ring", () => {
    render(
      <ApiKeyInput
        value="sk-test-key"
        onChange={vi.fn()}
        label="API Key"
        id="test-api-key"
      />,
    );

    const input = screen.getByLabelText("API Key");
    expectSharedFocusRing(input);

    const visibilityButton = screen.getByRole("button", {
      name: "apiKeyInput.show",
    });
    expectSharedFocusRing(visibilityButton);
  });

  it("consolidates McpWizardModal fields onto shared Input and Textarea", () => {
    render(
      <McpWizardModal isOpen={true} onClose={vi.fn()} onApply={vi.fn()} />,
    );

    const argsTextarea = screen.getByPlaceholderText(
      "mcp.wizard.argsPlaceholder",
    );
    const envTextarea = screen.getByPlaceholderText(
      "mcp.wizard.envPlaceholder",
    );
    expectSharedFocusRing(argsTextarea);
    expectSharedFocusRing(envTextarea);

    // Switch to HTTP type to verify Headers textarea as well
    fireEvent.click(screen.getByRole("radio", { name: /HTTP/i }));
    const headersTextarea = screen.getByPlaceholderText(
      "mcp.wizard.headersPlaceholder",
    );
    expectSharedFocusRing(headersTextarea);
  });

  it("applies shared focus-ring on OmoFormFields model combobox triggers", () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    render(
      <QueryClientProvider client={queryClient}>
        <OmoFormFields
          modelOptions={[{ value: "openai/gpt-5", label: "GPT-5" }]}
          agents={{}}
          onAgentsChange={vi.fn()}
          categories={{}}
          onCategoriesChange={vi.fn()}
          otherFieldsStr=""
          onOtherFieldsStrChange={vi.fn()}
        />
      </QueryClientProvider>,
    );

    const comboboxes = screen.getAllByRole("combobox");
    expect(comboboxes.length).toBeGreaterThan(0);
    for (const combobox of comboboxes) {
      expectSharedFocusRing(combobox);
    }
  });

  it("applies shared focus-ring on CodexFormFields reasoning-level combobox trigger", () => {
    function CodexFormWrapper() {
      const methods = useForm();
      return (
        <FormProvider {...methods}>
          <CodexFormFields
            codexApiKey=""
            onApiKeyChange={vi.fn()}
            shouldShowApiKeyLink={false}
            websiteUrl=""
            shouldShowSpeedTest={false}
            codexBaseUrl=""
            onBaseUrlChange={vi.fn()}
            isFullUrl={false}
            onFullUrlChange={vi.fn()}
            isEndpointModalOpen={false}
            onEndpointModalToggle={vi.fn()}
            autoSelect={false}
            onAutoSelectChange={vi.fn()}
            apiFormat="openai_responses"
            onApiFormatChange={vi.fn()}
            anthropicAuthField="ANTHROPIC_API_KEY"
            onAnthropicAuthFieldChange={vi.fn()}
            impersonateClaudeCode={false}
            onImpersonateClaudeCodeChange={vi.fn()}
            maxOutputTokens=""
            onMaxOutputTokensChange={vi.fn()}
            promptCacheRouting="auto"
            onPromptCacheRoutingChange={vi.fn()}
            speedTestEndpoints={[]}
            customUserAgent=""
            onCustomUserAgentChange={vi.fn()}
            localProxyHeadersOverride=""
            onLocalProxyHeadersOverrideChange={vi.fn()}
            localProxyBodyOverride=""
            onLocalProxyBodyOverrideChange={vi.fn()}
            catalogModels={[
              {
                model: "gpt-5-codex",
                displayName: "GPT-5 Codex",
                reasoningLevels: ["medium", "high"],
                defaultReasoningLevel: "medium",
              },
            ]}
            onCatalogModelsChange={vi.fn()}
          />
        </FormProvider>
      );
    }

    render(<CodexFormWrapper />);

    const comboboxes = screen.getAllByRole("combobox");
    expect(comboboxes.length).toBeGreaterThan(0);
    for (const combobox of comboboxes) {
      expectSharedFocusRing(combobox);
    }
  });

  it("applies focus-within ring on MarkdownEditor without ring suppression", () => {
    const { container } = render(
      <MarkdownEditor value="# Hello" onChange={vi.fn()} />,
    );

    const editorShell = container.querySelector(".focus-within\\:ring-2");
    expect(editorShell).toBeTruthy();
    expect(editorShell?.className).toContain("focus-within:ring-ring");
    expect(editorShell?.className).not.toMatch(/\bfocus-within:ring-0\b/);
  });

  it("keeps shared focus rings on UsageDateRangePicker inputs and names navigation buttons", () => {
    render(
      <UsageDateRangePicker
        selection={{ preset: "7d" }}
        onApply={vi.fn()}
        triggerLabel="Last 7 days"
      />,
    );

    const trigger = screen.getByRole("button", { name: /Last 7 days/i });
    fireEvent.click(trigger);

    const inputs = Array.from(
      document.querySelectorAll<HTMLInputElement>(
        'input[type="date"], input[type="time"]',
      ),
    );
    expect(inputs.length).toBeGreaterThanOrEqual(2);
    for (const input of inputs) {
      expectSharedFocusRing(input);
    }

    expect(
      screen.getByRole("button", { name: "Previous month" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Next month" }),
    ).toBeInTheDocument();
  });
});
