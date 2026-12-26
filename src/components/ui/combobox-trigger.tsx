import * as React from "react";
import { cn } from "@/lib/utils";

export type ComboboxTriggerProps = Omit<
  React.ButtonHTMLAttributes<HTMLButtonElement>,
  "role" | "aria-controls" | "aria-expanded"
> & {
  "aria-expanded"?: boolean;
  "aria-controls": string;
} & (
    | { "aria-label": string; "aria-labelledby"?: string }
    | { "aria-labelledby": string; "aria-label"?: string }
  );

const ComboboxTrigger = React.forwardRef<
  HTMLButtonElement,
  ComboboxTriggerProps
>(({ className, type = "button", ...props }, ref) => (
  <button
    ref={ref}
    type={type}
    role="combobox"
    className={cn(
      "flex h-9 w-full items-center justify-between whitespace-nowrap rounded-md border border-input bg-background px-3 py-1 text-sm shadow-sm focus-ring disabled:cursor-not-allowed disabled:opacity-50",
      className,
    )}
    {...props}
  />
));
ComboboxTrigger.displayName = "ComboboxTrigger";

export { ComboboxTrigger };
