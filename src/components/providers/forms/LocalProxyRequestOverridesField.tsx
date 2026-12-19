import { useTranslation } from "react-i18next";
import { FormFieldRow } from "@/components/ui/accessible-field";
import { FormLabel } from "@/components/ui/form";
import { Textarea } from "@/components/ui/textarea";
import {
  parseBodyOverrideJson,
  parseHeaderOverrideJson,
} from "@/lib/requestOverrides";

interface LocalProxyRequestOverridesFieldProps {
  headersJson: string;
  bodyJson: string;
  onHeadersJsonChange: (value: string) => void;
  onBodyJsonChange: (value: string) => void;
}

export function LocalProxyRequestOverridesField({
  headersJson,
  bodyJson,
  onHeadersJsonChange,
  onBodyJsonChange,
}: LocalProxyRequestOverridesFieldProps) {
  const { t } = useTranslation();
  const headerError = parseHeaderOverrideJson(headersJson).error;
  const bodyError = parseBodyOverrideJson(bodyJson).error;
  const headerErrorMessage = headerError
    ? t("providerForm.localProxyHeaderOverridesInvalidDetail", {
        error: headerError,
        defaultValue: "Header 覆盖格式错误：{{error}}",
      })
    : undefined;
  const bodyErrorMessage = bodyError
    ? t("providerForm.localProxyBodyOverridesInvalidDetail", {
        error: bodyError,
        defaultValue: "Body 覆盖格式错误：{{error}}",
      })
    : undefined;

  return (
    <div className="space-y-3">
      <div className="space-y-1">
        <FormLabel>
          {t("providerForm.localProxyRequestOverrides", {
            defaultValue: "本地代理请求覆盖",
          })}
        </FormLabel>
        <p className="text-xs text-muted-foreground">
          {t("providerForm.localProxyRequestOverridesHint", {
            defaultValue:
              "仅在本地路由/代理接管后生效，应用于协议转换后的上游请求。",
          })}
        </p>
      </div>

      <div className="grid gap-3 md:grid-cols-2">
        <FormFieldRow
          className="space-y-2"
          labelClassName="text-xs text-muted-foreground"
          label={t("providerForm.localProxyHeaderOverrides", {
            defaultValue: "Header 覆盖",
          })}
          error={headerErrorMessage}
        >
          {(controlProps) => (
            <Textarea
              {...controlProps}
              value={headersJson}
              onChange={(event) => onHeadersJsonChange(event.target.value)}
              placeholder={'{\n  "X-Provider": "cc-switch"\n}'}
              className="min-h-[132px] resize-y font-mono text-xs"
            />
          )}
        </FormFieldRow>

        <FormFieldRow
          className="space-y-2"
          labelClassName="text-xs text-muted-foreground"
          label={t("providerForm.localProxyBodyOverrides", {
            defaultValue: "Body 覆盖",
          })}
          error={bodyErrorMessage}
        >
          {(controlProps) => (
            <Textarea
              {...controlProps}
              value={bodyJson}
              onChange={(event) => onBodyJsonChange(event.target.value)}
              placeholder={'{\n  "temperature": 0.2\n}'}
              className="min-h-[132px] resize-y font-mono text-xs"
            />
          )}
        </FormFieldRow>
      </div>
    </div>
  );
}
