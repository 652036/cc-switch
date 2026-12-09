import * as React from "react";
import { cn } from "@/lib/utils";

export type ComboboxTriggerProps =
  React.ButtonHTMLAttributes<HTMLButtonElement>;

const ComboboxTrigger = React.forwardRef<
  HTMLButtonElement,
  ComboboxTriggerProps
>(({ className, type = "button", ...props }, ref) => (
  <button
    ref={ref}
    type={type}
    role="combobox"
    className={cn(
      "flex h-9 w-full items-center justify-between whitespace-nowrap rounded-md border border-border-default bg-background px-3 py-1 text-sm shadow-sm focus-ring disabled:cursor-not-allowed disabled:opacity-50",
      className,
    )}
    {...props}
  />
));
ComboboxTrigger.displayName = "ComboboxTrigger";

export { ComboboxTrigger };
