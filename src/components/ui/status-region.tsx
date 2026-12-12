import * as React from "react";
import { cn } from "@/lib/utils";

export interface StatusRegionProps
  extends React.HTMLAttributes<HTMLDivElement> {
  politeness?: "polite" | "assertive";
  atomic?: boolean;
}

const StatusRegion = React.forwardRef<HTMLDivElement, StatusRegionProps>(
  ({ politeness = "polite", atomic = true, className, ...props }, ref) => {
    const role = politeness === "assertive" ? "alert" : "status";

    return (
      <div
        ref={ref}
        role={role}
        aria-live={politeness}
        aria-atomic={atomic ? "true" : "false"}
        className={cn(className)}
        {...props}
      />
    );
  },
);
StatusRegion.displayName = "StatusRegion";

export { StatusRegion };
