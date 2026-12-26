import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { FormErrorText } from "@/components/ui/accessible-field";
import { ToggleOptionButton } from "@/components/ui/toggle-option-button";
import { ComboboxTrigger } from "@/components/ui/combobox-trigger";
import { ThemeSettings } from "@/components/settings/ThemeSettings";
import { LanguageSettings } from "@/components/settings/LanguageSettings";

const mockSetTheme = vi.fn();
vi.mock("@/components/theme-provider", () => ({
  useTheme: () => ({
    theme: "dark",
    setTheme: mockSetTheme,
  }),
}));

describe("ARIA semantics for switches, comboboxes, toggles & inline errors (WCAG 2.2)", () => {
  it("renders FormErrorText with role='alert' and aria-atomic='true'", () => {
    render(<FormErrorText id="api-key-error">API key is required</FormErrorText>);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveAttribute("id", "api-key-error");
    expect(alert).toHaveAttribute("aria-atomic", "true");
    expect(alert).toHaveTextContent("API key is required");
  });

  it("renders ToggleOptionButton with explicit aria-pressed state", () => {
    render(
      <div>
        <ToggleOptionButton active={true}>Selected</ToggleOptionButton>
        <ToggleOptionButton active={false}>Unselected</ToggleOptionButton>
      </div>,
    );

    expect(screen.getByRole("button", { name: "Selected" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.getByRole("button", { name: "Unselected" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
  });

  it("renders ComboboxTrigger with combobox role, accessible name, and aria-controls", () => {
    render(
      <ComboboxTrigger
        aria-label="Select model"
        aria-controls="model-listbox"
        aria-expanded={false}
      >
        claude-sonnet-4
      </ComboboxTrigger>,
    );

    const trigger = screen.getByRole("combobox", { name: "Select model" });
    expect(trigger).toHaveAttribute("aria-controls", "model-listbox");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
  });

  it("exposes aria-pressed state on ThemeSettings and LanguageSettings option buttons", () => {
    const onLanguageChange = vi.fn();
    render(
      <div>
        <ThemeSettings />
        <LanguageSettings value="en" onChange={onLanguageChange} />
      </div>,
    );

    const pressedButtons = screen
      .getAllByRole("button")
      .filter((btn) => btn.hasAttribute("aria-pressed"));
    expect(pressedButtons.length).toBeGreaterThanOrEqual(6);
    expect(
      pressedButtons.filter((btn) => btn.getAttribute("aria-pressed") === "true")
        .length,
    ).toBeGreaterThanOrEqual(2);
  });
});
