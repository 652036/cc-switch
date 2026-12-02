import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Checkbox } from "@/components/ui/checkbox";
import { DeepLinkImportRequest } from "../../lib/api/deeplink";
import { decodeBase64Utf8 } from "../../lib/utils/base64";

export function PromptConfirmation({
  request,
  activateAfterImport,
  onActivateAfterImportChange,
}: {
  request: DeepLinkImportRequest;
  activateAfterImport: boolean;
  onActivateAfterImportChange: (checked: boolean) => void;
}) {
  const { t } = useTranslation();
  const contentPreviewLabelId = "deeplink-prompt-content-preview-label";
  const activationId = "deeplink-prompt-activate-after-import";
  const activationDescriptionId = `${activationId}-description`;

  const decodedContent = useMemo(() => {
    if (!request.content) return "";
    return decodeBase64Utf8(request.content);
  }, [request.content]);

  return (
    <div className="space-y-4">
      <h3 className="text-lg font-semibold">{t("deeplink.prompt.title")}</h3>

      <div>
        <label className="block text-sm font-medium text-muted-foreground">
          {t("deeplink.prompt.app")}
        </label>
        <div className="mt-1 text-sm capitalize">{request.app}</div>
      </div>

      <div>
        <label className="block text-sm font-medium text-muted-foreground">
          {t("deeplink.prompt.name")}
        </label>
        <div className="mt-1 text-sm">{request.name}</div>
      </div>

      {request.description && (
        <div>
          <label className="block text-sm font-medium text-muted-foreground">
            {t("deeplink.prompt.description")}
          </label>
          <div className="mt-1 text-sm">{request.description}</div>
        </div>
      )}

      <div>
        <div
          id={contentPreviewLabelId}
          className="block text-sm font-medium text-muted-foreground"
        >
          {t("deeplink.prompt.contentPreview")}
        </div>
        <pre
          aria-labelledby={contentPreviewLabelId}
          className="mt-1 max-h-48 overflow-auto bg-muted/50 p-2 rounded text-xs whitespace-pre-wrap break-all border"
        >
          {decodedContent}
        </pre>
      </div>

      <div className="space-y-1 border-t border-border-default pt-3">
        <label
          htmlFor={activationId}
          className="flex items-start gap-2 text-sm font-medium"
        >
          <Checkbox
            id={activationId}
            checked={activateAfterImport}
            onCheckedChange={onActivateAfterImportChange}
            aria-describedby={activationDescriptionId}
          />
          <span>{t("deeplink.prompt.activateAfterImport")}</span>
        </label>
        <p
          id={activationDescriptionId}
          className="pl-6 text-xs text-muted-foreground"
        >
          {t("deeplink.prompt.activationDescription")}
        </p>
      </div>

      {activateAfterImport && (
        <div className="text-yellow-600 dark:text-yellow-500 text-sm flex items-center gap-2">
          <span>⚠️</span>
          <span>{t("deeplink.prompt.enabledWarning")}</span>
        </div>
      )}
    </div>
  );
}
