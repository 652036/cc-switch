import * as React from "react";
import { cn } from "@/lib/utils";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";

export interface FormErrorTextProps
  extends React.HTMLAttributes<HTMLParagraphElement> {
  id?: string;
}

export function FormErrorText({
  id,
  className,
  children,
  ...props
}: FormErrorTextProps) {
  if (!children) return null;
  return (
    <p
      id={id}
      role="alert"
      aria-atomic="true"
      className={cn("text-xs text-destructive", className)}
      {...props}
    >
      {children}
    </p>
  );
}

export interface FormFieldRenderProps {
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
}

export interface FormFieldRowProps {
  label: React.ReactNode;
  description?: React.ReactNode;
  error?: React.ReactNode;
  id?: string;
  className?: string;
  labelClassName?: string;
  descriptionClassName?: string;
  errorClassName?: string;
  children: (controlProps: FormFieldRenderProps) => React.ReactNode;
}

export function FormFieldRow({
  label,
  description,
  error,
  id: providedId,
  className,
  labelClassName,
  descriptionClassName,
  errorClassName,
  children,
}: FormFieldRowProps) {
  const generatedId = React.useId();
  const id = providedId ?? generatedId;
  const descriptionId = description ? `${id}-description` : undefined;
  const errorId = error ? `${id}-error` : undefined;
  const describedBy =
    [descriptionId, errorId].filter(Boolean).join(" ") || undefined;

  return (
    <div className={cn("space-y-1.5", className)}>
      <Label htmlFor={id} className={labelClassName}>
        {label}
      </Label>
      {children({
        id,
        "aria-describedby": describedBy,
        ...(error ? { "aria-invalid": true } : {}),
      })}
      {description ? (
        <p
          id={descriptionId}
          className={cn("text-xs text-muted-foreground", descriptionClassName)}
        >
          {description}
        </p>
      ) : null}
      {error ? (
        <p
          id={errorId}
          role="alert"
          aria-atomic="true"
          className={cn("text-xs text-destructive", errorClassName)}
        >
          {error}
        </p>
      ) : null}
    </div>
  );
}

export interface LabeledSwitchRowProps {
  label: React.ReactNode;
  description?: React.ReactNode;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  id?: string;
  className?: string;
  labelClassName?: string;
  descriptionClassName?: string;
}

export function LabeledSwitchRow({
  label,
  description,
  checked,
  onCheckedChange,
  disabled,
  id: providedId,
  className,
  labelClassName,
  descriptionClassName,
}: LabeledSwitchRowProps) {
  const generatedId = React.useId();
  const id = providedId ?? generatedId;
  const descriptionId = description ? `${id}-description` : undefined;

  return (
    <div
      className={cn(
        "flex items-center justify-between gap-4 rounded-lg border border-border-default p-4",
        className,
      )}
    >
      <div className="space-y-0.5">
        <Label
          htmlFor={id}
          className={cn("text-sm font-medium cursor-pointer", labelClassName)}
        >
          {label}
        </Label>
        {description ? (
          <p
            id={descriptionId}
            className={cn(
              "text-xs text-muted-foreground",
              descriptionClassName,
            )}
          >
            {description}
          </p>
        ) : null}
      </div>
      <Switch
        id={id}
        checked={checked}
        onCheckedChange={onCheckedChange}
        disabled={disabled}
        aria-describedby={descriptionId}
      />
    </div>
  );
}
