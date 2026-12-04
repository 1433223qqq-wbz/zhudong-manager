import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "@/lib/toast";
import { Switch } from "@/components/ui/switch";
import { Label } from "@/components/ui/label";
import {
  settingsApi,
  type RectifierConfig,
  type OptimizerConfig,
} from "@/lib/api/settings";
import { extractErrorMessage } from "@/utils/errorUtils";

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
  const [isSavingRectifier, setIsSavingRectifier] = useState(false);
  const [isSavingOptimizer, setIsSavingOptimizer] = useState(false);
  const mountedRef = useRef(true);
  const savingRectifierRef = useRef(false);
  const savingOptimizerRef = useRef(false);

  useEffect(() => {
    mountedRef.current = true;
    void Promise.allSettled([
      settingsApi.getRectifierConfig().then((data) => {
        if (mountedRef.current) setConfig(data);
      }),
      settingsApi.getOptimizerConfig().then((data) => {
        if (mountedRef.current) setOptimizerConfig(data);
      }),
    ]).then((results) => {
      if (results[0].status === "rejected") {
        console.error("Failed to load rectifier config:", results[0].reason);
      }
      if (results[1].status === "rejected") {
        console.error("Failed to load optimizer config:", results[1].reason);
      }
      if (mountedRef.current) {
        setIsLoading(false);
      }
    });
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const handleChange = async (updates: Partial<RectifierConfig>) => {
    if (savingRectifierRef.current) return;
    const prevConfig = config;
    const newConfig = { ...prevConfig, ...updates };
    savingRectifierRef.current = true;
    setIsSavingRectifier(true);
    setConfig(newConfig);
    try {
      await settingsApi.setRectifierConfig(newConfig);
    } catch (e) {
      console.error("Failed to save rectifier config:", e);
      toast.error(extractErrorMessage(e) || String(e));
      try {
        const fresh = await settingsApi.getRectifierConfig();
        if (mountedRef.current) {
          setConfig(fresh);
        }
      } catch {
        if (mountedRef.current) {
          setConfig(prevConfig);
        }
      }
    } finally {
      savingRectifierRef.current = false;
      if (mountedRef.current) {
        setIsSavingRectifier(false);
      }
    }
  };

  const handleOptimizerChange = async (updates: Partial<OptimizerConfig>) => {
    if (savingOptimizerRef.current) return;
    const prevConfig = optimizerConfig;
    const newConfig = { ...prevConfig, ...updates };
    savingOptimizerRef.current = true;
    setIsSavingOptimizer(true);
    setOptimizerConfig(newConfig);
    try {
      await settingsApi.setOptimizerConfig(newConfig);
    } catch (e) {
      console.error("Failed to save optimizer config:", e);
      toast.error(extractErrorMessage(e) || String(e));
      try {
        const fresh = await settingsApi.getOptimizerConfig();
        if (mountedRef.current) {
          setOptimizerConfig(fresh);
        }
      } catch {
        if (mountedRef.current) {
          setOptimizerConfig(prevConfig);
        }
      }
    } finally {
      savingOptimizerRef.current = false;
      if (mountedRef.current) {
        setIsSavingOptimizer(false);
      }
    }
  };

  if (isLoading) return null;

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <div className="space-y-0.5">
          <Label>{t("settings.advanced.rectifier.enabled")}</Label>
        </div>
        <Switch
          checked={config.enabled}
          disabled={isSavingRectifier}
          onCheckedChange={(checked) => void handleChange({ enabled: checked })}
        />
      </div>

      <div className="space-y-4">
        <h4 className="text-sm font-medium text-fg-2">
          {t("settings.advanced.rectifier.requestGroup")}
        </h4>
        <div className="flex items-center justify-between pl-4">
          <div className="space-y-0.5">
            <Label>{t("settings.advanced.rectifier.thinkingSignature")}</Label>
            <p className="text-xs text-fg-2">
              {t("settings.advanced.rectifier.thinkingSignatureDescription")}
            </p>
          </div>
          <Switch
            checked={config.requestThinkingSignature}
            disabled={isSavingRectifier || !config.enabled}
            onCheckedChange={(checked) =>
              void handleChange({ requestThinkingSignature: checked })
            }
          />
        </div>
        <div className="flex items-center justify-between pl-4">
          <div className="space-y-0.5">
            <Label>{t("settings.advanced.rectifier.thinkingBudget")}</Label>
            <p className="text-xs text-fg-2">
              {t("settings.advanced.rectifier.thinkingBudgetDescription")}
            </p>
          </div>
          <Switch
            checked={config.requestThinkingBudget}
            disabled={isSavingRectifier || !config.enabled}
            onCheckedChange={(checked) =>
              void handleChange({ requestThinkingBudget: checked })
            }
          />
        </div>
        <div className="flex items-center justify-between pl-4">
          <div className="space-y-0.5">
            <Label>{t("settings.advanced.rectifier.mediaFallback")}</Label>
            <p className="text-xs text-fg-2">
              {t("settings.advanced.rectifier.mediaFallbackDescription")}
            </p>
          </div>
          <Switch
            checked={config.requestMediaFallback}
            disabled={isSavingRectifier || !config.enabled}
            onCheckedChange={(checked) =>
              void handleChange({ requestMediaFallback: checked })
            }
          />
        </div>
        <div className="flex items-center justify-between pl-8">
          <div className="space-y-0.5">
            <Label>{t("settings.advanced.rectifier.mediaHeuristic")}</Label>
            <p className="text-xs text-fg-2">
              {t("settings.advanced.rectifier.mediaHeuristicDescription")}
            </p>
          </div>
          <Switch
            checked={config.requestMediaHeuristic}
            disabled={
              isSavingRectifier ||
              !config.enabled ||
              !config.requestMediaFallback
            }
            onCheckedChange={(checked) =>
              void handleChange({ requestMediaHeuristic: checked })
            }
          />
        </div>
      </div>

      <div className="border-t pt-6 mt-6">
        <div className="space-y-1 mb-4">
          <h3 className="text-sm font-medium">
            {t("settings.advanced.optimizer.title")}
          </h3>
          <p className="text-xs text-fg-2">
            {t("settings.advanced.optimizer.description")}
          </p>
        </div>

        <div className="space-y-4">
          <div className="flex items-center justify-between">
            <div className="space-y-0.5">
              <Label>{t("settings.advanced.optimizer.enabled")}</Label>
            </div>
            <Switch
              checked={optimizerConfig.enabled}
              disabled={isSavingOptimizer}
              onCheckedChange={(checked) =>
                void handleOptimizerChange({ enabled: checked })
              }
            />
          </div>

          <div className="space-y-4 pl-4">
            <div className="flex items-center justify-between">
              <div className="space-y-0.5">
                <Label>
                  {t("settings.advanced.optimizer.thinkingOptimizer")}
                </Label>
                <p className="text-xs text-fg-2">
                  {t(
                    "settings.advanced.optimizer.thinkingOptimizerDescription",
                  )}
                </p>
              </div>
              <Switch
                checked={optimizerConfig.thinkingOptimizer}
                disabled={isSavingOptimizer || !optimizerConfig.enabled}
                onCheckedChange={(checked) =>
                  void handleOptimizerChange({ thinkingOptimizer: checked })
                }
              />
            </div>

            <div className="flex items-center justify-between">
              <div className="space-y-0.5">
                <Label>{t("settings.advanced.optimizer.cacheInjection")}</Label>
                <p className="text-xs text-fg-2">
                  {t("settings.advanced.optimizer.cacheInjectionDescription")}
                </p>
              </div>
              <Switch
                checked={optimizerConfig.cacheInjection}
                disabled={isSavingOptimizer || !optimizerConfig.enabled}
                onCheckedChange={(checked) =>
                  void handleOptimizerChange({ cacheInjection: checked })
                }
              />
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
