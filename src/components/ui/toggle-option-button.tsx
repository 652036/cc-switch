import * as React from "react";
import { cn } from "@/lib/utils";

export interface ToggleOptionButtonProps
  extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "aria-pressed"> {
  active: boolean;
}

const ToggleOptionButton = React.forwardRef<
  HTMLButtonElement,
  ToggleOptionButtonProps
>(({ active, className, type = "button", ...props }, ref) => (
  <button
    ref={ref}
    type={type}
    aria-pressed={active}
    className={cn(className)}
    {...props}
  />
));
ToggleOptionButton.displayName = "ToggleOptionButton";

export { ToggleOptionButton };
