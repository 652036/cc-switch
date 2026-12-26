import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { LabeledSwitchRow } from "@/components/ui/accessible-field";
import {
  settingsApi,
  type RectifierConfig,
  type OptimizerConfig,
} from "@/lib/api/settings";

export function RectifierConfigPanel() {
  const { t } = useTranslation();
  const [config, setConfig] = useState<RectifierConfig>({
    enabled: true,
    requestThinkingSignature: true,
    requestThinkingBudget: true,
    requestMediaFallback: true,
    requestMediaHeuristic: true,
  });
  const [optimizerConfig, setOptimizerConfig] = useState<OptimizerConfig>({
    enabled: false,
    thinkingOptimizer: true,
    cacheInjection: true,
  });
  const [isLoading, setIsLoading] = useState(true);

  useEffect(() => {
    settingsApi
      .getRectifierConfig()
      .then(setConfig)
      .catch((e) => console.error("Failed to load rectifier config:", e))
      .finally(() => setIsLoading(false));
    settingsApi
      .getOptimizerConfig()
      .then(setOptimizerConfig)
      .catch((e) => console.error("Failed to load optimizer config:", e));
  }, []);

  const handleChange = async (updates: Partial<RectifierConfig>) => {
    const newConfig = { ...config, ...updates };
    setConfig(newConfig);
    try {
      await settingsApi.setRectifierConfig(newConfig);
    } catch (e) {
      console.error("Failed to save rectifier config:", e);
      toast.error(String(e));
      setConfig(config);
    }
  };

  const handleOptimizerChange = async (updates: Partial<OptimizerConfig>) => {
    const newConfig = { ...optimizerConfig, ...updates };
    setOptimizerConfig(newConfig);
    try {
      await settingsApi.setOptimizerConfig(newConfig);
    } catch (e) {
      console.error("Failed to save optimizer config:", e);
      toast.error(String(e));
      setOptimizerConfig(optimizerConfig);
    }
  };

  if (isLoading) return null;

  return (
    <div className="space-y-6">
      <LabeledSwitchRow
        label={t("settings.advanced.rectifier.enabled")}
        description={t("settings.advanced.rectifier.enabledDescription")}
        checked={config.enabled}
        onCheckedChange={(checked) => handleChange({ enabled: checked })}
        className="border-0 p-0 rounded-none"
      />

      <div className="space-y-4">
        <h3 className="text-sm font-medium text-muted-foreground">
          {t("settings.advanced.rectifier.requestGroup")}
        </h3>
        <LabeledSwitchRow
          label={t("settings.advanced.rectifier.thinkingSignature")}
          description={t(
            "settings.advanced.rectifier.thinkingSignatureDescription",
          )}
          checked={config.requestThinkingSignature}
          disabled={!config.enabled}
          onCheckedChange={(checked) =>
            handleChange({ requestThinkingSignature: checked })
          }
          className="border-0 p-0 rounded-none pl-4"
        />
        <LabeledSwitchRow
          label={t("settings.advanced.rectifier.thinkingBudget")}
          description={t(
            "settings.advanced.rectifier.thinkingBudgetDescription",
          )}
          checked={config.requestThinkingBudget}
          disabled={!config.enabled}
          onCheckedChange={(checked) =>
            handleChange({ requestThinkingBudget: checked })
          }
          className="border-0 p-0 rounded-none pl-4"
        />
        <LabeledSwitchRow
          label={t("settings.advanced.rectifier.mediaFallback")}
          description={t(
            "settings.advanced.rectifier.mediaFallbackDescription",
          )}
          checked={config.requestMediaFallback}
          disabled={!config.enabled}
          onCheckedChange={(checked) =>
            handleChange({ requestMediaFallback: checked })
          }
          className="border-0 p-0 rounded-none pl-4"
        />
        <LabeledSwitchRow
          label={t("settings.advanced.rectifier.mediaHeuristic")}
          description={t(
            "settings.advanced.rectifier.mediaHeuristicDescription",
          )}
          checked={config.requestMediaHeuristic}
          disabled={!config.enabled || !config.requestMediaFallback}
          onCheckedChange={(checked) =>
            handleChange({ requestMediaHeuristic: checked })
          }
          className="border-0 p-0 rounded-none pl-8"
        />
      </div>

      <div className="border-t pt-6 mt-6">
        <div className="space-y-1 mb-4">
          <h3 className="text-sm font-medium">
            {t("settings.advanced.optimizer.title")}
          </h3>
          <p className="text-xs text-muted-foreground">
            {t("settings.advanced.optimizer.description")}
          </p>
        </div>

        <div className="space-y-4">
          <LabeledSwitchRow
            label={t("settings.advanced.optimizer.enabled")}
            checked={optimizerConfig.enabled}
            onCheckedChange={(checked) =>
              handleOptimizerChange({ enabled: checked })
            }
            className="border-0 p-0 rounded-none"
          />

          <div className="space-y-4 pl-4">
            <LabeledSwitchRow
              label={t("settings.advanced.optimizer.thinkingOptimizer")}
              description={t(
                "settings.advanced.optimizer.thinkingOptimizerDescription",
              )}
              checked={optimizerConfig.thinkingOptimizer}
              disabled={!optimizerConfig.enabled}
              onCheckedChange={(checked) =>
                handleOptimizerChange({ thinkingOptimizer: checked })
              }
              className="border-0 p-0 rounded-none"
            />

            <LabeledSwitchRow
              label={t("settings.advanced.optimizer.cacheInjection")}
              description={t(
                "settings.advanced.optimizer.cacheInjectionDescription",
              )}
              checked={optimizerConfig.cacheInjection}
              disabled={!optimizerConfig.enabled}
              onCheckedChange={(checked) =>
                handleOptimizerChange({ cacheInjection: checked })
              }
              className="border-0 p-0 rounded-none"
            />
          </div>
        </div>
      </div>
    </div>
  );
}
