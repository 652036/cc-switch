import * as React from "react";
import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";

export interface StatusRegionProps
  extends React.HTMLAttributes<HTMLDivElement> {
  politeness?: "polite" | "assertive";
  atomic?: boolean;
  busy?: boolean;
}

const StatusRegion = React.forwardRef<HTMLDivElement, StatusRegionProps>(
  (
    { politeness = "polite", atomic = true, busy, className, ...props },
    ref,
  ) => {
    const role = politeness === "assertive" ? "alert" : "status";

    return (
      <div
        ref={ref}
        role={role}
        aria-live={politeness}
        aria-atomic={atomic ? "true" : "false"}
        aria-busy={busy ? "true" : undefined}
        className={cn(className)}
        {...props}
      />
    );
  },
);
StatusRegion.displayName = "StatusRegion";

export interface LoadingStatusProps
  extends React.HTMLAttributes<HTMLDivElement> {
  label?: string;
  spinnerClassName?: string;
  iconClassName?: string;
}

const LoadingStatus = React.forwardRef<HTMLDivElement, LoadingStatusProps>(
  (
    { label, spinnerClassName, iconClassName, className, children, ...props },
    ref,
  ) => {
    const { t } = useTranslation();
    const resolvedLabel = label ?? t("common.loading");

    return (
      <StatusRegion
        ref={ref}
        busy
        className={cn("flex items-center justify-center", className)}
        {...props}
      >
        {children ?? (
          <>
            <Loader2
              className={cn(
                "h-6 w-6 animate-spin text-muted-foreground",
                spinnerClassName,
                iconClassName,
              )}
              aria-hidden="true"
            />
            <span className="sr-only">{resolvedLabel}</span>
          </>
        )}
      </StatusRegion>
    );
  },
);
LoadingStatus.displayName = "LoadingStatus";

export { StatusRegion, LoadingStatus };
