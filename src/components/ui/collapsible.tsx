import * as React from "react";
import * as CollapsiblePrimitive from "@radix-ui/react-collapsible";
import { ChevronDown, ChevronRight } from "lucide-react";
import { cn } from "@/lib/utils";

const Collapsible = CollapsiblePrimitive.Root;

const CollapsibleTrigger = CollapsiblePrimitive.CollapsibleTrigger;

const CollapsibleContent = CollapsiblePrimitive.CollapsibleContent;

export interface CollapsibleSectionProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: React.ReactNode;
  icon?: React.ReactNode;
  badge?: React.ReactNode;
  actions?: React.ReactNode;
  chevronPosition?: "left" | "right";
  className?: string;
  headerClassName?: string;
  triggerClassName?: string;
  contentClassName?: string;
  children: React.ReactNode;
}

function CollapsibleSection({
  open,
  onOpenChange,
  title,
  icon,
  badge,
  actions,
  chevronPosition = "left",
  className,
  headerClassName,
  triggerClassName,
  contentClassName,
  children,
}: CollapsibleSectionProps) {
  const chevron = open ? (
    <ChevronDown
      aria-hidden="true"
      className="h-4 w-4 shrink-0 text-muted-foreground"
    />
  ) : (
    <ChevronRight
      aria-hidden="true"
      className="h-4 w-4 shrink-0 text-muted-foreground"
    />
  );

  return (
    <Collapsible open={open} onOpenChange={onOpenChange} className={className}>
      <div
        className={cn(
          "flex items-center justify-between gap-2",
          headerClassName,
        )}
      >
        <CollapsibleTrigger
          type="button"
          className={cn(
            "flex min-w-0 flex-1 items-center gap-2 text-left transition-colors focus-ring",
            triggerClassName,
          )}
        >
          {chevronPosition === "left" && chevron}
          {icon}
          <span className="min-w-0 truncate">{title}</span>
          {badge}
          {chevronPosition === "right" && (
            <span className="ml-auto inline-flex items-center">{chevron}</span>
          )}
        </CollapsibleTrigger>
        {actions ? (
          <div className="flex shrink-0 items-center gap-2">{actions}</div>
        ) : null}
      </div>
      <CollapsibleContent className={contentClassName}>
        {children}
      </CollapsibleContent>
    </Collapsible>
  );
}

export {
  Collapsible,
  CollapsibleTrigger,
  CollapsibleContent,
  CollapsibleSection,
};
