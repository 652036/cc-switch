import React from "react";
import { Switch } from "@/components/ui/switch";

type PromptToggleBaseProps = {
  enabled: boolean;
  onChange: (enabled: boolean) => void;
  disabled?: boolean;
};

export type PromptToggleProps = PromptToggleBaseProps &
  (
    | { "aria-label": string; "aria-labelledby"?: string }
    | { "aria-label"?: string; "aria-labelledby": string }
  );

/**
 * Toggle 开关组件（提示词专用）
 * 启用时为绿色，禁用时为灰色
 */
const PromptToggle: React.FC<PromptToggleProps> = ({
  enabled,
  onChange,
  disabled = false,
  "aria-label": ariaLabel,
  "aria-labelledby": ariaLabelledBy,
}) => {
  return (
    <Switch
      checked={enabled}
      onCheckedChange={onChange}
      disabled={disabled}
      aria-label={ariaLabel}
      aria-labelledby={ariaLabelledBy}
      className="data-[state=unchecked]:bg-gray-300 dark:data-[state=unchecked]:bg-gray-600"
    />
  );
};

export default PromptToggle;
