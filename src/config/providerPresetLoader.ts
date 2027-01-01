import { useEffect, useState } from "react";
import type { AppId } from "@/lib/api";
import type { ProviderPreset } from "./claudeProviderPresets";
import type { CodexProviderPreset } from "./codexProviderPresets";
import type { GeminiProviderPreset } from "./geminiProviderPresets";
import type { OpenCodeProviderPreset } from "./opencodeProviderPresets";
import type { OpenClawProviderPreset } from "./openclawProviderPresets";
import type { HermesProviderPreset } from "./hermesProviderPresets";
import type { ClaudeDesktopProviderPreset } from "./claudeDesktopProviderPresets";

export interface AppPresetMap {
  claude: ProviderPreset[];
  codex: CodexProviderPreset[];
  gemini: GeminiProviderPreset[];
  opencode: OpenCodeProviderPreset[];
  openclaw: OpenClawProviderPreset[];
  hermes: HermesProviderPreset[];
  "claude-desktop": ClaudeDesktopProviderPreset[];
}

export type PresetSupportedAppId = keyof AppPresetMap;

const presetCache = new Map<
  PresetSupportedAppId,
  AppPresetMap[PresetSupportedAppId]
>();
const inFlightLoads = new Map<
  PresetSupportedAppId,
  Promise<AppPresetMap[PresetSupportedAppId]>
>();

export function isPresetSupportedAppId(
  appId: AppId,
): appId is PresetSupportedAppId {
  return (
    appId === "claude" ||
    appId === "codex" ||
    appId === "gemini" ||
    appId === "opencode" ||
    appId === "openclaw" ||
    appId === "hermes" ||
    appId === "claude-desktop"
  );
}

export function getCachedAppPresets<K extends PresetSupportedAppId>(
  appId: K,
): AppPresetMap[K] | undefined {
  return presetCache.get(appId) as AppPresetMap[K] | undefined;
}

export async function loadAppPresets<K extends PresetSupportedAppId>(
  appId: K,
): Promise<AppPresetMap[K]> {
  const cached = presetCache.get(appId);
  if (cached) {
    return cached as AppPresetMap[K];
  }

  const inFlight = inFlightLoads.get(appId);
  if (inFlight) {
    return inFlight as Promise<AppPresetMap[K]>;
  }

  let promise: Promise<AppPresetMap[PresetSupportedAppId]>;
  switch (appId) {
    case "claude":
      promise = import("./claudeProviderPresets").then(
        (m) => m.providerPresets,
      );
      break;
    case "codex":
      promise = import("./codexProviderPresets").then(
        (m) => m.codexProviderPresets,
      );
      break;
    case "gemini":
      promise = import("./geminiProviderPresets").then(
        (m) => m.geminiProviderPresets,
      );
      break;
    case "opencode":
      promise = import("./opencodeProviderPresets").then(
        (m) => m.opencodeProviderPresets,
      );
      break;
    case "openclaw":
      promise = import("./openclawProviderPresets").then(
        (m) => m.openclawProviderPresets,
      );
      break;
    case "hermes":
      promise = import("./hermesProviderPresets").then(
        (m) => m.hermesProviderPresets,
      );
      break;
    case "claude-desktop":
      promise = import("./claudeDesktopProviderPresets").then(
        (m) => m.claudeDesktopProviderPresets,
      );
      break;
  }

  const tracked = promise
    .then((presets) => {
      presetCache.set(appId, presets);
      return presets;
    })
    .finally(() => {
      inFlightLoads.delete(appId);
    });

  inFlightLoads.set(appId, tracked);
  return tracked as Promise<AppPresetMap[K]>;
}

export function useAppPresets(
  appId: AppId,
): AppPresetMap[PresetSupportedAppId] | null {
  const supported = isPresetSupportedAppId(appId) ? appId : null;
  const [presets, setPresets] = useState<
    AppPresetMap[PresetSupportedAppId] | null
  >(() => (supported ? (getCachedAppPresets(supported) ?? null) : null));

  useEffect(() => {
    if (!supported) {
      setPresets(null);
      return;
    }

    const cached = getCachedAppPresets(supported);
    if (cached) {
      setPresets(cached);
      return;
    }

    setPresets(null);
    let cancelled = false;
    void loadAppPresets(supported)
      .then((loaded) => {
        if (!cancelled) {
          setPresets(loaded);
        }
      })
      .catch((error) => {
        console.error(
          `[presets] Failed to load presets for ${supported}:`,
          error,
        );
      });

    return () => {
      cancelled = true;
    };
  }, [supported]);

  return presets;
}
