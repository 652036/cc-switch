import React from "react";
import { cn } from "@/lib/utils";

interface ListItemRowProps {
  isLast?: boolean;
  className?: string;
  children: React.ReactNode;
}

export const ListItemRow: React.FC<ListItemRowProps> = ({
  isLast,
  className,
  children,
}) => {
  return (
    <div
      className={cn(
        "group flex items-center gap-3 px-4 py-2.5 hover:bg-muted/50 transition-colors",
        !isLast && "border-b border-border-default",
        className,
      )}
    >
      {children}
    </div>
  );
};

export interface ListItemRowActionsProps
  extends React.HTMLAttributes<HTMLDivElement> {
  alwaysVisible?: boolean;
}

export const ListItemRowActions = React.forwardRef<
  HTMLDivElement,
  ListItemRowActionsProps
>(({ alwaysVisible = false, className, ...props }, ref) => (
  <div
    ref={ref}
    className={cn(
      "flex items-center gap-0.5 flex-shrink-0",
      alwaysVisible ? "opacity-100" : "focus-reveal",
      className,
    )}
    {...props}
  />
));
ListItemRowActions.displayName = "ListItemRowActions";
