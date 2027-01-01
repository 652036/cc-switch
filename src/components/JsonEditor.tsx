import React, { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Wand2 } from "lucide-react";
import { toast } from "sonner";
import { formatJSON } from "@/utils/formatters";

interface JsonEditorBaseProps {
  className?: string;
  id?: string;
  ariaDescribedBy?: string;
  ariaInvalid?: boolean;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  darkMode?: boolean;
  rows?: number;
  showValidation?: boolean;
  language?: "json" | "javascript";
  height?: string | number;
  showMinimap?: boolean; // 添加此属性以防未来使用
  readOnly?: boolean;
}

type JsonEditorAccessibleNameProps =
  | { ariaLabel: string; ariaLabelledBy?: string }
  | { ariaLabel?: string; ariaLabelledBy: string };

export type JsonEditorProps = JsonEditorBaseProps &
  JsonEditorAccessibleNameProps;

type JsonEditorCoreComponent = React.ComponentType<
  JsonEditorProps & { autoFocusOnMount?: boolean }
>;

let cachedCoreComponent: JsonEditorCoreComponent | null = null;
let coreLoadPromise: Promise<JsonEditorCoreComponent> | null = null;

function loadJsonEditorCore(): Promise<JsonEditorCoreComponent> {
  if (cachedCoreComponent) {
    return Promise.resolve(cachedCoreComponent);
  }
  if (!coreLoadPromise) {
    coreLoadPromise = import("./JsonEditorCore").then((mod) => {
      cachedCoreComponent = mod.default;
      return mod.default;
    });
  }
  return coreLoadPromise;
}

const JsonEditor: React.FC<JsonEditorProps> = (props) => {
  const {
    id,
    className = "",
    ariaLabel,
    ariaLabelledBy,
    ariaDescribedBy,
    ariaInvalid,
    value,
    onChange,
    placeholder: placeholderText = "",
    rows = 3,
    language = "json",
    height,
    readOnly = false,
  } = props;

  const { t } = useTranslation();
  const [CoreComponent, setCoreComponent] =
    useState<JsonEditorCoreComponent | null>(() => cachedCoreComponent);
  const shouldAutoFocusRef = useRef(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const triggerUpgrade = useCallback((focusAfterLoad = false) => {
    if (focusAfterLoad) {
      shouldAutoFocusRef.current = true;
    }
    if (cachedCoreComponent) {
      setCoreComponent(() => cachedCoreComponent);
      return;
    }
    void loadJsonEditorCore()
      .then((component) => {
        if (mountedRef.current) {
          setCoreComponent(() => component);
        }
      })
      .catch((error) => {
        console.error("[JsonEditor] Failed to load CodeMirror core:", error);
      });
  }, []);

  useEffect(() => {
    if (CoreComponent) return;
    const node = containerRef.current;
    if (!node || typeof IntersectionObserver === "undefined") return;

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          observer.disconnect();
          triggerUpgrade(false);
        }
      },
      { rootMargin: "120px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [CoreComponent, triggerUpgrade]);

  if (CoreComponent) {
    return (
      <CoreComponent {...props} autoFocusOnMount={shouldAutoFocusRef.current} />
    );
  }

  const isFullHeight = height === "100%";
  const hasExplicitHeight = height !== undefined;
  const heightValue =
    typeof height === "number" ? `${height}px` : (height ?? undefined);
  const minHeightPx = hasExplicitHeight ? undefined : Math.max(1, rows) * 18;

  const handleFallbackFormat = () => {
    if (!value.trim()) return;
    try {
      const formatted = formatJSON(value);
      onChange(formatted);
      toast.success(t("common.formatSuccess", { defaultValue: "格式化成功" }), {
        closeButton: true,
      });
    } catch (error) {
      const errorMessage =
        error instanceof Error ? error.message : String(error);
      toast.error(
        t("common.formatError", {
          defaultValue: "格式化失败：{{error}}",
          error: errorMessage,
        }),
      );
    }
  };

  return (
    <div
      ref={containerRef}
      style={{ width: "100%", height: isFullHeight ? "100%" : "auto" }}
      className={`visible-scrollbars ${isFullHeight ? "flex flex-col" : ""} ${className}`}
      onPointerEnter={() => triggerUpgrade(false)}
      onPointerDown={() => triggerUpgrade(true)}
    >
      <textarea
        id={id}
        value={value}
        onChange={(event) => {
          if (!readOnly) {
            onChange(event.target.value);
          }
        }}
        onFocus={() => triggerUpgrade(true)}
        placeholder={placeholderText}
        readOnly={readOnly}
        rows={rows}
        aria-label={ariaLabel}
        aria-labelledby={ariaLabelledBy}
        aria-describedby={ariaDescribedBy}
        aria-invalid={ariaInvalid}
        spellCheck={false}
        style={{
          width: "100%",
          height: isFullHeight ? undefined : (heightValue ?? "auto"),
          minHeight: hasExplicitHeight
            ? undefined
            : `min(${minHeightPx}px, clamp(180px, 50vh, 560px))`,
          maxHeight: hasExplicitHeight
            ? undefined
            : "clamp(180px, 50vh, 560px)",
          fontFamily:
            "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, 'Liberation Mono', 'Courier New', monospace",
          fontSize: "14px",
        }}
        className={`${isFullHeight ? "flex-1 min-h-0" : ""} rounded-lg border border-border bg-transparent p-2.5 text-foreground focus:border-primary focus:outline-none resize-none`}
      />
      {language === "json" && !readOnly && (
        <button
          type="button"
          onClick={handleFallbackFormat}
          className={`${isFullHeight ? "mt-2 flex-shrink-0" : "mt-2"} inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-gray-700 dark:text-gray-300 hover:text-blue-600 dark:hover:text-blue-400 transition-colors`}
        >
          <Wand2 className="w-3.5 h-3.5" />
          {t("common.format", { defaultValue: "格式化" })}
        </button>
      )}
    </div>
  );
};

export default JsonEditor;
