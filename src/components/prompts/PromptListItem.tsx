import React, { useId } from "react";
import { useTranslation } from "react-i18next";
import { Edit3, Trash2 } from "lucide-react";
import { IconButton } from "@/components/ui/button";
import type { Prompt } from "@/lib/api";
import PromptToggle from "./PromptToggle";

interface PromptListItemProps {
  id: string;
  prompt: Prompt;
  onToggle: (id: string, enabled: boolean) => void;
  onEdit: (id: string) => void;
  onDelete: (id: string) => void;
  disabled?: boolean;
  deleteDisabled?: boolean;
  deleteTitle?: string;
}

const PromptListItem: React.FC<PromptListItemProps> = ({
  id,
  prompt,
  onToggle,
  onEdit,
  onDelete,
  disabled = false,
  deleteDisabled = false,
  deleteTitle,
}) => {
  const { t } = useTranslation();
  const headingId = useId();

  const enabled = prompt.enabled === true;
  const deleteLabel = deleteTitle ?? t("common.delete");

  return (
    <div className="group relative h-16 rounded-xl border border-border-default bg-muted/50 p-4 transition-all duration-300 hover:bg-muted hover:border-border-default/80 hover:shadow-sm">
      <div className="flex items-center gap-4 h-full">
        {/* Toggle 开关 */}
        <div className="flex-shrink-0">
          <PromptToggle
            enabled={enabled}
            onChange={(newEnabled) => onToggle(id, newEnabled)}
            disabled={disabled}
            aria-labelledby={headingId}
          />
        </div>

        <div className="flex-1 min-w-0">
          <h3 id={headingId} className="font-medium text-foreground mb-1">
            {prompt.name}
          </h3>
          {prompt.description && (
            <p className="text-sm text-muted-foreground truncate">
              {prompt.description}
            </p>
          )}
        </div>

        <div className="flex items-center gap-2 flex-shrink-0">
          <IconButton
            type="button"
            variant="ghost"
            label={t("common.edit")}
            onClick={() => onEdit(id)}
            disabled={disabled}
            className="disabled:opacity-100"
            title={t("common.edit")}
          >
            <Edit3 size={16} />
          </IconButton>
          <IconButton
            type="button"
            variant="ghost"
            label={deleteLabel}
            onClick={() => onDelete(id)}
            disabled={disabled || deleteDisabled}
            className="hover:text-red-500 hover:bg-red-100 disabled:opacity-100 dark:hover:text-red-400 dark:hover:bg-red-500/10"
            title={deleteLabel}
          >
            <Trash2 size={16} />
          </IconButton>
        </div>
      </div>
    </div>
  );
};

export default PromptListItem;
