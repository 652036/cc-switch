import { useState, useEffect } from "react";
import type { ProviderCategory } from "@/types";
import type { AppId } from "@/lib/api";
import {
  getCachedAppPresets,
  loadAppPresets,
  type PresetSupportedAppId,
} from "@/config/providerPresetLoader";

interface UseProviderCategoryProps {
  appId: AppId;
  selectedPresetId: string | null;
  isEditMode: boolean;
  initialCategory?: ProviderCategory;
}

/**
 * 管理供应商类别状态
 * 根据选择的预设自动更新类别
 */
export function useProviderCategory({
  appId,
  selectedPresetId,
  isEditMode,
  initialCategory,
}: UseProviderCategoryProps) {
  const [category, setCategory] = useState<ProviderCategory | undefined>(
    // 编辑模式：使用 initialCategory
    isEditMode ? initialCategory : undefined,
  );

  useEffect(() => {
    // 编辑模式：只在初始化时设置，后续不自动更新
    if (isEditMode) {
      setCategory(initialCategory);
      return;
    }

    if (selectedPresetId === "custom") {
      setCategory("custom");
      return;
    }

    if (!selectedPresetId) return;

    // 从预设 ID 提取索引
    const match = selectedPresetId.match(
      /^(claude|codex|gemini|opencode|openclaw|hermes)-(\d+)$/,
    );
    if (!match) return;

    const [, type, indexStr] = match;
    const index = parseInt(indexStr, 10);
    if (type !== appId) return;

    const presetAppId = type as PresetSupportedAppId;
    const resolveFromPresets = (
      presets: Array<{ category?: ProviderCategory; isOfficial?: boolean }>,
    ) => {
      const preset = presets[index];
      if (!preset) return;
      if (presetAppId === "codex" || presetAppId === "claude") {
        setCategory(
          preset.category || (preset.isOfficial ? "official" : undefined),
        );
      } else {
        setCategory(preset.category || undefined);
      }
    };

    const cached = getCachedAppPresets(presetAppId);
    if (cached) {
      resolveFromPresets(cached);
      return;
    }

    let cancelled = false;
    void loadAppPresets(presetAppId).then((presets) => {
      if (!cancelled) {
        resolveFromPresets(presets);
      }
    });

    return () => {
      cancelled = true;
    };
  }, [appId, selectedPresetId, isEditMode, initialCategory]);

  return { category, setCategory };
}
