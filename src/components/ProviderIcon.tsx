import React, { useEffect, useId, useMemo, useState } from "react";
import { scopeSvgIds } from "@/icons/scopeSvgIds";
import { cn } from "@/lib/utils";

type ExtractedIconsModule = typeof import("@/icons/extracted");

let cachedIconsModule: ExtractedIconsModule | null = null;
let iconsModulePromise: Promise<ExtractedIconsModule> | null = null;

function loadIconsModule(): Promise<ExtractedIconsModule> {
  if (cachedIconsModule) {
    return Promise.resolve(cachedIconsModule);
  }
  if (!iconsModulePromise) {
    iconsModulePromise = import("@/icons/extracted").then((mod) => {
      cachedIconsModule = mod;
      return mod;
    });
  }
  return iconsModulePromise;
}

interface ProviderIconProps {
  icon?: string; // 图标名称
  name: string; // 供应商名称（用于 fallback）
  color?: string; // 自定义颜色 (Deprecated, kept for compatibility but ignored for SVG)
  size?: number | string; // 尺寸
  className?: string;
  showFallback?: boolean; // 是否显示 fallback
}

export const ProviderIcon: React.FC<ProviderIconProps> = ({
  icon,
  name,
  color,
  size = 32,
  className,
  showFallback = true,
}) => {
  const [iconsModule, setIconsModule] = useState<ExtractedIconsModule | null>(
    cachedIconsModule,
  );

  useEffect(() => {
    if (!icon || iconsModule) {
      return;
    }
    let cancelled = false;
    void loadIconsModule()
      .then((mod) => {
        if (!cancelled) {
          setIconsModule(mod);
        }
      })
      .catch(() => {
        // Keep fallback behavior if the async chunk fails to load.
      });
    return () => {
      cancelled = true;
    };
  }, [icon, iconsModule]);

  const rawInstanceId = useId();
  const svgIdPrefix = useMemo(
    () => `pi-${rawInstanceId.replace(/[^a-zA-Z0-9_-]/g, "")}`,
    [rawInstanceId],
  );

  // 获取内联 SVG 字符串（为内部 id 添加实例唯一前缀，避免重复 DOM ID）
  const iconSvg = useMemo(() => {
    if (
      icon &&
      iconsModule &&
      !iconsModule.isUrlIcon(icon) &&
      iconsModule.hasIcon(icon)
    ) {
      return scopeSvgIds(iconsModule.getIcon(icon), svgIdPrefix);
    }
    return "";
  }, [icon, iconsModule, svgIdPrefix]);

  // 获取图标 URL（URL_ICONS 列表中的 SVG / 光栅图片）
  const iconUrl = useMemo(() => {
    if (icon && iconsModule && iconsModule.isUrlIcon(icon)) {
      return iconsModule.getIconUrl(icon);
    }
    return "";
  }, [icon, iconsModule]);

  // 计算尺寸样式
  const sizeStyle = useMemo(() => {
    const sizeValue = typeof size === "number" ? `${size}px` : size;
    return {
      width: sizeValue,
      height: sizeValue,
      fontSize: sizeValue,
      lineHeight: 1,
    };
  }, [size]);

  // 获取有效颜色：优先使用传入的有效 color，否则从元数据获取 defaultColor
  const effectiveColor = useMemo(() => {
    if (color && typeof color === "string" && color.trim() !== "") {
      return color;
    }
    if (icon && iconsModule) {
      const metadata = iconsModule.getIconMetadata(icon);
      if (metadata?.defaultColor && metadata.defaultColor !== "currentColor") {
        return metadata.defaultColor;
      }
    }
    return undefined;
  }, [color, icon, iconsModule]);

  // 图标注册表异步加载中时渲染固定尺寸透明占位符，避免布局偏移
  if (icon && !iconsModule) {
    return (
      <span
        aria-hidden="true"
        className={cn(
          "inline-flex items-center justify-center flex-shrink-0",
          className,
        )}
        style={sizeStyle}
      />
    );
  }

  // 内联 SVG 渲染（支持 CSS currentColor 着色）
  if (iconSvg) {
    return (
      <span
        className={cn(
          "inline-flex items-center justify-center flex-shrink-0",
          className,
        )}
        title={name}
        style={{ ...sizeStyle, color: effectiveColor }}
        dangerouslySetInnerHTML={{ __html: iconSvg }}
      />
    );
  }

  // URL-based 图标（大型 SVG / 光栅图片）：以 <img> 渲染
  if (iconUrl) {
    return (
      <img
        src={iconUrl}
        alt={name}
        title={name}
        className={cn(
          "inline-flex items-center justify-center flex-shrink-0 object-contain",
          className,
        )}
        style={{ width: sizeStyle.width, height: sizeStyle.height }}
        loading="lazy"
      />
    );
  }

  // Fallback：显示首字母
  if (showFallback) {
    const initials = name
      .split(" ")
      .map((word) => word[0])
      .join("")
      .toUpperCase()
      .slice(0, 2);
    const fallbackFontSize =
      typeof size === "number" ? `${Math.max(size * 0.5, 12)}px` : "0.5em";
    return (
      <span
        className={cn(
          "inline-flex items-center justify-center flex-shrink-0 rounded-lg",
          "bg-muted text-muted-foreground font-semibold",
          className,
        )}
        title={name}
        style={sizeStyle}
      >
        <span
          style={{
            fontSize: fallbackFontSize,
          }}
        >
          {initials}
        </span>
      </span>
    );
  }

  return null;
};
