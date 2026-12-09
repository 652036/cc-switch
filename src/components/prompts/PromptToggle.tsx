import React from "react";
import { Switch } from "@/components/ui/switch";

interface PromptToggleProps {
  enabled: boolean;
  onChange: (enabled: boolean) => void;
  disabled?: boolean;
}

/**
 * Toggle 开关组件（提示词专用）
 * 启用时为绿色，禁用时为灰色
 */
const PromptToggle: React.FC<PromptToggleProps> = ({
  enabled,
  onChange,
  disabled = false,
}) => {
  return (
    <Switch
      checked={enabled}
      onCheckedChange={onChange}
      disabled={disabled}
      className="data-[state=unchecked]:bg-gray-300 dark:data-[state=unchecked]:bg-gray-600"
    />
  );
};

export default PromptToggle;
