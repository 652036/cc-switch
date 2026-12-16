import { useEffect } from "react";
import { render, screen } from "@testing-library/react";
import { FormProvider, useForm } from "react-hook-form";
import { Search } from "lucide-react";
import { describe, expect, it, vi } from "vitest";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Alert, AlertTitle } from "@/components/ui/alert";
import { Button, IconButton } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  FormControl,
  FormField,
  FormItem,
  FormMessage,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { StatusRegion } from "@/components/ui/status-region";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ImportExportSection } from "@/components/settings/ImportExportSection";

describe("WCAG 2.2 Accessibility Batch Shared Primitives", () => {
  it("TabsList supports wrapping layout for 320px reflow", () => {
    render(
      <Tabs defaultValue="a">
        <TabsList>
          <TabsTrigger value="a">General</TabsTrigger>
          <TabsTrigger value="b">Proxy</TabsTrigger>
        </TabsList>
      </Tabs>,
    );

    const tablist = screen.getByRole("tablist");
    expect(tablist).toHaveClass("flex-wrap");
    expect(tablist).not.toHaveClass("h-9");
  });

  it("AccordionTrigger renders configurable headingLevel without nesting headings", () => {
    const { container } = render(
      <Accordion type="single" collapsible>
        <AccordionItem value="item-1">
          <AccordionTrigger headingLevel={2}>Section Two</AccordionTrigger>
          <AccordionContent>Content</AccordionContent>
        </AccordionItem>
        <AccordionItem value="item-2">
          <AccordionTrigger headingLevel={4}>Section Four</AccordionTrigger>
          <AccordionContent>Content</AccordionContent>
        </AccordionItem>
      </Accordion>,
    );

    const h2 = screen.getByRole("heading", { level: 2, name: "Section Two" });
    expect(h2.tagName).toBe("H2");
    const h4 = screen.getByRole("heading", { level: 4, name: "Section Four" });
    expect(h4.tagName).toBe("H4");
    expect(container.querySelectorAll("h3")).toHaveLength(0);
  });

  it("AlertTitle defaults to paragraph and supports custom heading tags", () => {
    render(
      <>
        <Alert>
          <AlertTitle>Default Alert Title</AlertTitle>
        </Alert>
        <Alert>
          <AlertTitle as="h3">Heading Alert Title</AlertTitle>
        </Alert>
      </>,
    );

    const defaultTitle = screen.getByText("Default Alert Title");
    expect(defaultTitle.tagName).toBe("P");

    const headingTitle = screen.getByRole("heading", {
      level: 3,
      name: "Heading Alert Title",
    });
    expect(headingTitle.tagName).toBe("H3");
  });

  it("IconButton asChild keeps the interactive element visible to assistive technology", () => {
    render(
      <IconButton asChild label="Open search">
        <a href="#search">
          <Search aria-hidden="true" />
        </a>
      </IconButton>,
    );

    const link = screen.getByRole("link", { name: "Open search" });
    expect(link).toHaveAttribute("href", "#search");
    expect(link).not.toHaveAttribute("aria-hidden");
    expect(link).not.toHaveAttribute("type");
    expect(link.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
  });

  it("IconButton icon-xs and Checkbox enforce 24px minimum target sizes", () => {
    render(
      <div>
        <IconButton size="icon-xs" label="Compact action">
          <Search className="h-3 w-3" />
        </IconButton>
        <Checkbox aria-label="Accept option" />
      </div>,
    );

    const compactBtn = screen.getByRole("button", { name: "Compact action" });
    expect(compactBtn).toHaveClass("h-6", "w-6", "min-h-6", "min-w-6");

    const checkbox = screen.getByRole("checkbox", { name: "Accept option" });
    expect(checkbox.parentElement).toHaveClass("hit-target-24", "h-6", "w-6");
  });

  it("StatusRegion renders polite status and assertive alert live regions", () => {
    render(
      <>
        <StatusRegion>Loading items...</StatusRegion>
        <StatusRegion politeness="assertive">Connection failed</StatusRegion>
      </>,
    );

    const polite = screen.getByRole("status");
    expect(polite).toHaveAttribute("aria-live", "polite");
    expect(polite).toHaveAttribute("aria-atomic", "true");
    expect(polite).toHaveTextContent("Loading items...");

    const assertive = screen.getByRole("alert");
    expect(assertive).toHaveAttribute("aria-live", "assertive");
    expect(assertive).toHaveAttribute("aria-atomic", "true");
    expect(assertive).toHaveTextContent("Connection failed");
  });

  it("FormMessage renders role=alert and aria-atomic=true when error is present", async () => {
    function ErrorForm() {
      const form = useForm({ defaultValues: { name: "" } });
      useEffect(() => {
        form.setError("name", { type: "manual", message: "Name is required" });
      }, [form]);
      return (
        <FormProvider {...form}>
          <FormField
            control={form.control}
            name="name"
            render={({ field }) => (
              <FormItem>
                <FormControl>
                  <Input aria-label="Name" {...field} />
                </FormControl>
                <FormMessage />
              </FormItem>
            )}
          />
        </FormProvider>
      );
    }

    render(<ErrorForm />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("aria-atomic", "true");
    expect(alert).toHaveTextContent("Name is required");
  });

  it("ImportExportSection announces error as alert and success as polite status", () => {
    const baseProps = {
      selectedFile: "/tmp/backup.sql",
      errorMessage: "Invalid backup",
      backupId: null,
      isImporting: false,
      onSelectFile: vi.fn(),
      onImport: vi.fn(),
      onExport: vi.fn(),
      onClear: vi.fn(),
    };
    const { rerender } = render(
      <ImportExportSection {...baseProps} status="error" />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Invalid backup");

    rerender(
      <ImportExportSection
        {...baseProps}
        status="success"
        errorMessage={null}
        backupId="backup-123"
      />,
    );
    expect(screen.getByRole("status")).toBeInTheDocument();
  });

  it("Switch, Button variant=mcp, and Input apply high-contrast non-text border and surface classes", () => {
    render(
      <div>
        <Switch
          aria-label="Enable feature"
          checked={false}
          onCheckedChange={vi.fn()}
        />
        <Button variant="mcp">Add MCP</Button>
        <Input aria-label="Endpoint URL" />
      </div>,
    );

    const sw = screen.getByRole("switch", { name: "Enable feature" });
    expect(sw.className).toContain("data-[state=checked]:bg-emerald-700");
    expect(sw.className).toContain("data-[state=unchecked]:bg-gray-500");

    const mcpBtn = screen.getByRole("button", { name: "Add MCP" });
    expect(mcpBtn.className).toContain("bg-emerald-700");

    const input = screen.getByRole("textbox", { name: "Endpoint URL" });
    expect(input.className).toContain("border-input");
  });
});
