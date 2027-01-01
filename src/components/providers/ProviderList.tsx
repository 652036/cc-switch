import { CSS } from "@dnd-kit/utilities";
import {
  DndContext,
  closestCenter,
  type Announcements,
  type ScreenReaderInstructions,
} from "@dnd-kit/core";
import {
  SortableContext,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { AnimatePresence, motion } from "framer-motion";
import { AlertTriangle, Search, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import type { Provider } from "@/types";
import type { AppId } from "@/lib/api";
import { providersApi } from "@/lib/api/providers";
import { extractErrorMessage } from "@/utils/errorUtils";
import { useDragSort } from "@/hooks/useDragSort";
import {
  useOpenClawLiveProviderIds,
  useOpenClawDefaultModel,
} from "@/hooks/useOpenClaw";
import {
  useHermesLiveProviderIds,
  useHermesModelConfig,
} from "@/hooks/useHermes";
import { useStreamCheck } from "@/hooks/useStreamCheck";
import { ProviderCard } from "@/components/providers/ProviderCard";
import { ProviderEmptyState } from "@/components/providers/ProviderEmptyState";
import {
  useAutoFailoverEnabled,
  useFailoverQueue,
  useAddToFailoverQueue,
  useRemoveFromFailoverQueue,
  useAppProviderHealth,
  createDefaultProviderHealth,
} from "@/lib/query/failover";
import type { ProviderHealth } from "@/types/proxy";
import {
  useCurrentOmoProviderId,
  useCurrentOmoSlimProviderId,
} from "@/lib/query/omo";
import { Input } from "@/components/ui/input";
import { Button, IconButton } from "@/components/ui/button";
import { isTextEditableTarget } from "@/utils/domUtils";
import { usePiCurrentState } from "@/lib/query/pi";
import { isProxyAppId } from "@/config/appConfig";

interface ProviderListProps {
  providers: Record<string, Provider>;
  currentProviderId: string;
  appId: AppId;
  onSwitch: (provider: Provider) => void;
  onEdit: (provider: Provider) => void;
  onDelete: (provider: Provider) => void;
  onRemoveFromConfig?: (provider: Provider) => void;
  onDisableOmo?: () => void;
  onDisableOmoSlim?: () => void;
  onDuplicate: (provider: Provider) => void;
  onConfigureUsage?: (provider: Provider) => void;
  onOpenWebsite: (url: string) => void;
  onOpenTerminal?: (provider: Provider) => void;
  onCreate?: () => void;
  isLoading?: boolean;
  isProxyRunning?: boolean; // 代理服务运行状态
  isProxyTakeover?: boolean; // 代理接管模式（Live配置已被接管）
  activeProviderId?: string; // 代理当前实际使用的供应商 ID（用于故障转移模式下标注绿色边框）
  onSetAsDefault?: (provider: Provider, modelId?: string) => void; // OpenClaw: set as default model
}

export function ProviderList({
  providers,
  currentProviderId,
  appId,
  onSwitch,
  onEdit,
  onDelete,
  onRemoveFromConfig,
  onDisableOmo,
  onDisableOmoSlim,
  onDuplicate,
  onConfigureUsage,
  onOpenWebsite,
  onOpenTerminal,
  onCreate,
  isLoading = false,
  isProxyRunning = false,
  isProxyTakeover = false,
  activeProviderId,
  onSetAsDefault,
}: ProviderListProps) {
  const { t } = useTranslation();
  const { checkProvider, isChecking } = useStreamCheck(appId);
  const { sortedProviders, sensors, handleDragEnd, moveProvider } = useDragSort(
    providers,
    appId,
  );

  const { data: opencodeLiveIds } = useQuery({
    queryKey: ["opencodeLiveProviderIds"],
    queryFn: () => providersApi.getOpenCodeLiveProviderIds(),
    enabled: appId === "opencode",
  });

  // OpenClaw: 查询 live 配置中的供应商 ID 列表，用于判断 isInConfig
  const { data: openclawLiveIds } = useOpenClawLiveProviderIds(
    appId === "openclaw",
  );

  // Hermes: 查询 live 配置中的供应商 ID 列表，用于判断 isInConfig
  const { data: hermesLiveIds } = useHermesLiveProviderIds(appId === "hermes");

  // Hermes: 读取当前 model.provider，用于判断哪个供应商是"当前激活"（高亮）
  const { data: hermesModelConfig } = useHermesModelConfig(appId === "hermes");
  const hermesCurrentProviderId = hermesModelConfig?.provider;

  const opencodeLiveIdSet = useMemo(
    () => new Set(opencodeLiveIds ?? []),
    [opencodeLiveIds],
  );
  const openclawLiveIdSet = useMemo(
    () => new Set(openclawLiveIds ?? []),
    [openclawLiveIds],
  );
  const hermesLiveIdSet = useMemo(
    () => new Set(hermesLiveIds ?? []),
    [hermesLiveIds],
  );

  // 判断供应商是否已添加到配置（累加模式应用：OpenCode/OpenClaw/Hermes）
  const isProviderInConfig = useCallback(
    (providerId: string): boolean => {
      if (appId === "opencode") {
        return opencodeLiveIdSet.has(providerId);
      }
      if (appId === "openclaw") {
        return openclawLiveIdSet.has(providerId);
      }
      if (appId === "hermes") {
        return hermesLiveIdSet.has(providerId);
      }
      return true; // 其他应用始终返回 true
    },
    [appId, opencodeLiveIdSet, openclawLiveIdSet, hermesLiveIdSet],
  );

  // OpenClaw: query default model to determine which provider is default
  const { data: openclawDefaultModel } = useOpenClawDefaultModel(
    appId === "openclaw",
  );

  const isProviderDefaultModel = useCallback(
    (providerId: string): boolean => {
      if (appId !== "openclaw" || !openclawDefaultModel?.primary) return false;
      return openclawDefaultModel.primary.startsWith(providerId + "/");
    },
    [appId, openclawDefaultModel],
  );

  // Only apps with an explicit local-routing capability participate in
  // failover. Additive apps such as Pi never query or render this state.
  const supportsFailover = isProxyAppId(appId);
  const { data: isAutoFailoverEnabled } = useAutoFailoverEnabled(
    appId,
    supportsFailover,
  );
  const { data: failoverQueue } = useFailoverQueue(appId, supportsFailover);
  const addToQueue = useAddToFailoverQueue();
  const removeFromQueue = useRemoveFromFailoverQueue();

  const isFailoverModeActive =
    supportsFailover &&
    isProxyTakeover === true &&
    isAutoFailoverEnabled === true;

  const isOpenCode = appId === "opencode";
  const { data: currentOmoId } = useCurrentOmoProviderId(isOpenCode);
  const { data: currentOmoSlimId } = useCurrentOmoSlimProviderId(isOpenCode);

  const failoverPriorityMap = useMemo(() => {
    const map = new Map<string, number>();
    if (!isFailoverModeActive || !failoverQueue) return map;
    for (let i = 0; i < failoverQueue.length; i++) {
      map.set(failoverQueue[i].providerId, i + 1);
    }
    return map;
  }, [isFailoverModeActive, failoverQueue]);

  const shouldPollAppHealth =
    supportsFailover &&
    isProxyRunning &&
    isFailoverModeActive &&
    failoverPriorityMap.size > 0;
  const { data: appHealthList } = useAppProviderHealth(
    appId,
    shouldPollAppHealth,
  );
  const appHealthMap = useMemo(() => {
    if (!shouldPollAppHealth || !appHealthList) return undefined;
    const byId = new Map<string, ProviderHealth>();
    for (const item of appHealthList) {
      byId.set(item.provider_id, item);
    }
    const resolved = new Map<string, ProviderHealth>();
    for (const providerId of failoverPriorityMap.keys()) {
      resolved.set(
        providerId,
        byId.get(providerId) ?? createDefaultProviderHealth(providerId, appId),
      );
    }
    return resolved;
  }, [shouldPollAppHealth, appHealthList, failoverPriorityMap, appId]);

  const handleToggleFailover = useCallback(
    (providerId: string, enabled: boolean) => {
      if (enabled) {
        addToQueue.mutate({ appType: appId, providerId });
      } else {
        removeFromQueue.mutate({ appType: appId, providerId });
      }
    },
    [appId, addToQueue, removeFromQueue],
  );

  const [searchTerm, setSearchTerm] = useState("");
  const [isSearchOpen, setIsSearchOpen] = useState(false);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const { data: claudeDesktopStatus } = useQuery({
    queryKey: ["claudeDesktopStatus"],
    queryFn: () => providersApi.getClaudeDesktopStatus(),
    enabled: appId === "claude-desktop",
    refetchInterval: appId === "claude-desktop" ? 5000 : false,
  });
  const {
    data: piCurrentState,
    isSuccess: isPiCurrentStateSuccess,
    isError: isPiCurrentStateError,
    error: piCurrentStateError,
  } = usePiCurrentState(appId === "pi");
  const isPiAuthoritativeStateReady = appId !== "pi" || isPiCurrentStateSuccess;
  const piEnabledProviderIdSet = useMemo(
    () => new Set(piCurrentState?.enabledProviderIds ?? []),
    [piCurrentState?.enabledProviderIds],
  );
  const isPiProviderInConfig = useCallback(
    (provider: Provider): boolean => {
      if (!isPiAuthoritativeStateReady) return false;
      return piEnabledProviderIdSet.has(provider.id);
    },
    [isPiAuthoritativeStateReady, piEnabledProviderIdSet],
  );

  // 连通性检查不发真实请求、无封号/计费风险，直接执行（无需确认弹窗）。
  const handleTest = useCallback(
    (provider: Provider) => {
      checkProvider(provider.id, provider.name);
    },
    [checkProvider],
  );

  // Import current live config as default provider
  const queryClient = useQueryClient();
  const importMutation = useMutation({
    mutationFn: async (): Promise<boolean> => {
      if (appId === "opencode") {
        const count = await providersApi.importOpenCodeFromLive();
        return count > 0;
      }
      if (appId === "openclaw") {
        const count = await providersApi.importOpenClawFromLive();
        return count > 0;
      }
      if (appId === "hermes") {
        const count = await providersApi.importHermesFromLive();
        return count > 0;
      }
      if (appId === "claude-desktop") {
        const count = await providersApi.importClaudeDesktopFromClaude();
        return count > 0;
      }
      return providersApi.importDefault(appId);
    },
    onSuccess: (imported) => {
      if (imported) {
        queryClient.invalidateQueries({ queryKey: ["providers", appId] });
        if (appId === "claude-desktop") {
          queryClient.invalidateQueries({ queryKey: ["claudeDesktopStatus"] });
        }
        toast.success(t("provider.importCurrentDescription"));
      } else {
        toast.info(t("provider.noProviders"));
      }
    },
    onError: (error: unknown) => {
      // Tauri invoke 的 reject 值是后端序列化出的纯字符串而非 Error 对象，
      // 取 .message 只会得到 undefined（空 toast）。
      toast.error(extractErrorMessage(error) || t("settings.importFailed"));
      // 导入失败前也可能已产生需要上屏的副作用：GrokBuild 官方登录态下点
      // 导入，命令层会先补种官方条目、随后才因 live 不可导入而报错。
      queryClient.invalidateQueries({ queryKey: ["providers", appId] });
    },
  });

  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;

      const key = event.key.toLowerCase();
      if ((event.metaKey || event.ctrlKey) && key === "f") {
        // 正在输入框/可编辑区域中时不抢占 Ctrl+F（例如添加供应商表单里
        // ProviderPresetSelector 的搜索框），避免与其同名快捷键冲突。
        if (isTextEditableTarget(document.activeElement)) return;
        event.preventDefault();
        setIsSearchOpen(true);
        return;
      }

      if (key === "escape") {
        setIsSearchOpen(false);
      }
    };

    globalThis.addEventListener("keydown", handleKeyDown);
    return () => globalThis.removeEventListener("keydown", handleKeyDown);
  }, []);

  useEffect(() => {
    if (isSearchOpen) {
      const frame = requestAnimationFrame(() => {
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
      });
      return () => cancelAnimationFrame(frame);
    }
  }, [isSearchOpen]);

  const filteredProviders = useMemo(() => {
    const keyword = searchTerm.trim().toLowerCase();
    if (!keyword) return sortedProviders;
    return sortedProviders.filter((provider) => {
      const fields = [provider.name, provider.notes, provider.websiteUrl];
      return fields.some((field) =>
        field?.toString().toLowerCase().includes(keyword),
      );
    });
  }, [searchTerm, sortedProviders]);

  const claudeDesktopStatusMessages = useMemo(() => {
    if (appId !== "claude-desktop" || !claudeDesktopStatus) return [];

    const messages: string[] = [];
    if (!claudeDesktopStatus.supported) {
      messages.push(
        t("claudeDesktop.statusUnsupported", {
          defaultValue: "当前平台暂不支持 Claude Desktop 3P 配置写入。",
        }),
      );
      return messages;
    }

    if (claudeDesktopStatus.staleRawModels) {
      messages.push(
        t("claudeDesktop.statusStaleRawModels", {
          defaultValue:
            "Claude Desktop profile 中存在非 claude-* 模型名，新版 Claude Desktop 可能拒绝加载；重新切换当前供应商可修复。",
        }),
      );
    }
    if (claudeDesktopStatus.missingRouteMappings) {
      messages.push(
        t("claudeDesktop.statusMissingRouteMappings", {
          defaultValue:
            "当前供应商启用了模型映射，但没有有效路由；请编辑供应商并补全至少一个模型映射。",
        }),
      );
    }
    if (
      claudeDesktopStatus.mode === "proxy" &&
      !claudeDesktopStatus.gatewayTokenConfigured
    ) {
      messages.push(
        t("claudeDesktop.statusGatewayTokenMissing", {
          defaultValue:
            "当前本地路由 token 尚未生成；重新切换该供应商会写入新的本地 token。",
        }),
      );
    }

    const expected = claudeDesktopStatus.expectedBaseUrl?.replace(/\/+$/, "");
    const actual = claudeDesktopStatus.actualBaseUrl?.replace(/\/+$/, "");
    if (expected && actual && expected !== actual) {
      messages.push(
        t("claudeDesktop.statusBaseUrlMismatch", {
          expected,
          actual,
          defaultValue:
            "Claude Desktop profile 指向的地址与当前供应商不一致；当前为 {{actual}}，应为 {{expected}}。重新切换当前供应商可修复。",
        }),
      );
    }

    return messages;
  }, [appId, claudeDesktopStatus, t]);

  const piStateErrorMessages = [
    isPiCurrentStateError ? extractErrorMessage(piCurrentStateError) : "",
  ].filter(Boolean);
  const piStateErrorNotice =
    appId === "pi" && piStateErrorMessages.length > 0 ? (
      <div
        role="alert"
        className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-sm text-amber-900 dark:text-amber-200"
      >
        <div className="flex items-center gap-2 font-medium">
          <AlertTriangle className="h-4 w-4 shrink-0" />
          {t("pi.current.readFailed", {
            defaultValue: "无法读取 Pi 当前配置",
          })}
        </div>
        <p className="mt-1 text-xs leading-relaxed">
          {t("pi.current.stateUnavailableHint")}
          {piStateErrorMessages.length > 0
            ? ` ${piStateErrorMessages.join(" · ")}`
            : ""}
        </p>
      </div>
    ) : null;

  const dndAccessibility = useMemo(() => {
    const getProviderName = (id: string | number) => {
      const key = String(id);
      return providers[key]?.name || key;
    };

    const getProviderPosition = (id: string | number) => {
      const key = String(id);
      const index = filteredProviders.findIndex((item) => item.id === key);
      return index >= 0 ? index + 1 : null;
    };

    const total = filteredProviders.length;

    const screenReaderInstructions: ScreenReaderInstructions = {
      draggable: t("provider.dnd.instructions", {
        defaultValue:
          "To pick up a provider, press the space bar. While dragging, use the arrow keys to move the item. Press space again to drop the item in its new position, or press escape to cancel.",
      }),
    };

    const announcements: Announcements = {
      onDragStart({ active }) {
        return t("provider.dnd.pickedUp", {
          name: getProviderName(active.id),
          defaultValue: "Picked up provider {{name}}.",
        });
      },
      onDragOver({ active, over }) {
        const name = getProviderName(active.id);
        if (over) {
          const position = getProviderPosition(over.id);
          if (position !== null) {
            return t("provider.dnd.movedOver", {
              name,
              position,
              total,
              defaultValue:
                "Provider {{name}} moved to position {{position}} of {{total}}.",
            });
          }
        }
        return t("provider.dnd.movedOut", {
          name,
          defaultValue: "Provider {{name}} is no longer over a droppable area.",
        });
      },
      onDragEnd({ active, over }) {
        const name = getProviderName(active.id);
        if (over) {
          const position = getProviderPosition(over.id);
          if (position !== null) {
            return t("provider.dnd.droppedOver", {
              name,
              position,
              total,
              defaultValue:
                "Provider {{name}} dropped at position {{position}} of {{total}}.",
            });
          }
        }
        return t("provider.dnd.dropped", {
          name,
          defaultValue: "Provider {{name}} was dropped.",
        });
      },
      onDragCancel({ active }) {
        return t("provider.dnd.cancelled", {
          name: getProviderName(active.id),
          defaultValue:
            "Dragging was cancelled. Provider {{name}} was not moved.",
        });
      },
    };

    return { announcements, screenReaderInstructions };
  }, [filteredProviders, providers, t]);

  if (isLoading) {
    return (
      <div className="space-y-3">
        {[0, 1, 2].map((index) => (
          <div
            key={index}
            className="w-full border border-dashed rounded-lg h-28 border-muted-foreground/40 bg-muted/40"
          />
        ))}
      </div>
    );
  }

  if (sortedProviders.length === 0) {
    return (
      <div className="mt-4 space-y-4">
        {piStateErrorNotice}
        <ProviderEmptyState
          appId={appId}
          onCreate={appId === "pi" ? undefined : onCreate}
          onImport={appId === "pi" ? undefined : () => importMutation.mutate()}
        />
      </div>
    );
  }

  const renderProviderList = () => (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCenter}
      onDragEnd={handleDragEnd}
      accessibility={dndAccessibility}
    >
      <SortableContext
        items={filteredProviders.map((provider) => provider.id)}
        strategy={verticalListSortingStrategy}
      >
        <div className="space-y-3">
          {filteredProviders.map((provider, index) => {
            const isSearchFiltering = Boolean(searchTerm.trim());
            const canMoveUp = !isSearchFiltering && index > 0;
            const canMoveDown =
              !isSearchFiltering && index < filteredProviders.length - 1;
            const isOmo = provider.category === "omo";
            const isOmoSlim = provider.category === "omo-slim";
            const isOmoCurrent = isOmo && provider.id === (currentOmoId || "");
            const isOmoSlimCurrent =
              isOmoSlim && provider.id === (currentOmoSlimId || "");
            const isHermesCurrent =
              appId === "hermes" && hermesCurrentProviderId === provider.id;
            const isCurrent =
              appId === "pi"
                ? false
                : isOmo
                  ? isOmoCurrent
                  : isOmoSlim
                    ? isOmoSlimCurrent
                    : appId === "hermes"
                      ? isHermesCurrent
                      : provider.id === currentProviderId;
            return (
              <SortableProviderCard
                key={provider.id}
                provider={provider}
                isCurrent={isCurrent}
                appId={appId}
                isInConfig={
                  appId === "pi"
                    ? isPiProviderInConfig(provider)
                    : isProviderInConfig(provider.id)
                }
                isOmo={isOmo}
                isOmoSlim={isOmoSlim}
                onSwitch={onSwitch}
                onEdit={onEdit}
                onDelete={onDelete}
                onRemoveFromConfig={onRemoveFromConfig}
                onDisableOmo={onDisableOmo}
                onDisableOmoSlim={onDisableOmoSlim}
                onDuplicate={onDuplicate}
                onConfigureUsage={onConfigureUsage}
                onOpenWebsite={onOpenWebsite}
                onOpenTerminal={onOpenTerminal}
                onTest={handleTest}
                isTesting={isChecking(provider.id)}
                isProxyRunning={supportsFailover && isProxyRunning}
                isProxyTakeover={supportsFailover && isProxyTakeover}
                isAutoFailoverEnabled={isFailoverModeActive}
                failoverPriority={failoverPriorityMap.get(provider.id)}
                isInFailoverQueue={failoverPriorityMap.has(provider.id)}
                onToggleFailover={
                  supportsFailover ? handleToggleFailover : undefined
                }
                activeProviderId={
                  supportsFailover ? activeProviderId : undefined
                }
                isDefaultModel={
                  appId === "hermes"
                    ? isHermesCurrent
                    : isProviderDefaultModel(provider.id)
                }
                isRemovalProtected={
                  appId === "pi"
                    ? false
                    : appId === "hermes"
                      ? isHermesCurrent
                      : appId === "openclaw"
                        ? isProviderDefaultModel(provider.id)
                        : false
                }
                isStateChangeProtected={
                  appId === "pi" && !isPiAuthoritativeStateReady
                }
                onSetAsDefault={onSetAsDefault}
                onMoveProvider={moveProvider}
                canMoveUp={canMoveUp}
                canMoveDown={canMoveDown}
                health={
                  failoverPriorityMap.has(provider.id)
                    ? (appHealthMap?.get(provider.id) ?? null)
                    : null
                }
              />
            );
          })}
        </div>
      </SortableContext>
    </DndContext>
  );

  return (
    <div className="mt-4 space-y-4">
      {piStateErrorNotice}
      {claudeDesktopStatusMessages.length > 0 && (
        <div className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-sm text-amber-900 dark:text-amber-200">
          <div className="flex items-center gap-2 font-medium">
            <AlertTriangle className="h-4 w-4 shrink-0" />
            {t("claudeDesktop.statusTitle", {
              defaultValue: "Claude Desktop 配置需要检查",
            })}
          </div>
          <ul className="mt-2 space-y-1 text-xs leading-relaxed">
            {claudeDesktopStatusMessages.map((message) => (
              <li key={message}>{message}</li>
            ))}
          </ul>
        </div>
      )}
      <AnimatePresence>
        {isSearchOpen && (
          <motion.div
            key="provider-search"
            initial={{ opacity: 0, y: -8, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: -8, scale: 0.98 }}
            transition={{ duration: 0.18, ease: "easeOut" }}
            className="fixed left-1/2 top-[6.5rem] z-40 w-[min(90vw,26rem)] -translate-x-1/2 sm:right-6 sm:left-auto sm:translate-x-0"
          >
            <div className="p-4 space-y-3 border shadow-md rounded-2xl border-white/10 bg-background/95 shadow-black/20 backdrop-blur-md">
              <div className="relative flex items-center gap-2">
                <Search className="absolute w-4 h-4 -translate-y-1/2 pointer-events-none left-3 top-1/2 text-muted-foreground" />
                <Input
                  ref={searchInputRef}
                  value={searchTerm}
                  onChange={(event) => setSearchTerm(event.target.value)}
                  placeholder={t("provider.searchPlaceholder", {
                    defaultValue: "Search name, notes, or URL...",
                  })}
                  aria-label={t("provider.searchAriaLabel", {
                    defaultValue: "Search providers",
                  })}
                  className="pr-16 pl-9"
                />
                {searchTerm && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="absolute text-xs -translate-y-1/2 right-11 top-1/2"
                    onClick={() => setSearchTerm("")}
                  >
                    {t("common.clear", { defaultValue: "Clear" })}
                  </Button>
                )}
                <IconButton
                  variant="ghost"
                  className="ml-auto"
                  onClick={() => setIsSearchOpen(false)}
                  label={t("provider.searchCloseAriaLabel", {
                    defaultValue: "Close provider search",
                  })}
                >
                  <X className="w-4 h-4" />
                </IconButton>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted-foreground">
                <span>
                  {t("provider.searchScopeHint", {
                    defaultValue: "Matches provider name, notes, and URL.",
                  })}
                </span>
                <span>
                  {t("provider.searchCloseHint", {
                    defaultValue: "Press Esc to close",
                  })}
                </span>
              </div>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {filteredProviders.length === 0 ? (
        <div
          role="status"
          aria-live="polite"
          className="px-6 py-8 text-sm text-center border border-dashed rounded-lg border-border text-muted-foreground"
        >
          {t("provider.noSearchResults", {
            defaultValue: "No providers match your search.",
          })}
        </div>
      ) : (
        renderProviderList()
      )}
    </div>
  );
}

const NOOP_CONFIGURE_USAGE = () => undefined;

interface SortableProviderCardProps {
  provider: Provider;
  isCurrent: boolean;
  appId: AppId;
  isInConfig: boolean;
  isOmo: boolean;
  isOmoSlim: boolean;
  onSwitch: (provider: Provider) => void;
  onEdit: (provider: Provider) => void;
  onDelete: (provider: Provider) => void;
  onRemoveFromConfig?: (provider: Provider) => void;
  onDisableOmo?: () => void;
  onDisableOmoSlim?: () => void;
  onDuplicate: (provider: Provider) => void;
  onConfigureUsage?: (provider: Provider) => void;
  onOpenWebsite: (url: string) => void;
  onOpenTerminal?: (provider: Provider) => void;
  onTest?: (provider: Provider) => void;
  isTesting: boolean;
  isProxyRunning: boolean;
  isProxyTakeover: boolean;
  isAutoFailoverEnabled: boolean;
  failoverPriority?: number;
  isInFailoverQueue: boolean;
  onToggleFailover?: (providerId: string, enabled: boolean) => void;
  activeProviderId?: string;
  // OpenClaw: default model
  isDefaultModel?: boolean;
  isRemovalProtected?: boolean;
  isStateChangeProtected?: boolean;
  onSetAsDefault?: (provider: Provider, modelId?: string) => void;
  onMoveProvider?: (providerId: string, direction: "up" | "down") => void;
  canMoveUp?: boolean;
  canMoveDown?: boolean;
  health?: ProviderHealth | null;
}

const SortableProviderCard = memo(function SortableProviderCard({
  provider,
  isCurrent,
  appId,
  isInConfig,
  isOmo,
  isOmoSlim,
  onSwitch,
  onEdit,
  onDelete,
  onRemoveFromConfig,
  onDisableOmo,
  onDisableOmoSlim,
  onDuplicate,
  onConfigureUsage,
  onOpenWebsite,
  onOpenTerminal,
  onTest,
  isTesting,
  isProxyRunning,
  isProxyTakeover,
  isAutoFailoverEnabled,
  failoverPriority,
  isInFailoverQueue,
  onToggleFailover,
  activeProviderId,
  isDefaultModel,
  isRemovalProtected,
  isStateChangeProtected,
  onSetAsDefault,
  onMoveProvider,
  canMoveUp,
  canMoveDown,
  health,
}: SortableProviderCardProps) {
  const {
    setNodeRef,
    attributes,
    listeners,
    transform,
    transition,
    isDragging,
  } = useSortable({ id: provider.id });

  const style: CSSProperties = useMemo(
    () => ({
      transform: CSS.Transform.toString(transform),
      transition,
    }),
    [transform, transition],
  );

  const dragHandleProps = useMemo(
    () => ({
      attributes,
      listeners,
      isDragging,
    }),
    [attributes, listeners, isDragging],
  );

  const handleConfigureUsage = onConfigureUsage ?? NOOP_CONFIGURE_USAGE;

  const handleToggleFailover = useCallback(
    (enabled: boolean) => {
      onToggleFailover?.(provider.id, enabled);
    },
    [onToggleFailover, provider.id],
  );

  const handleSetAsDefault = useCallback(
    (modelId?: string) => {
      onSetAsDefault?.(provider, modelId);
    },
    [onSetAsDefault, provider],
  );

  const handleMoveUp = useCallback(() => {
    onMoveProvider?.(provider.id, "up");
  }, [onMoveProvider, provider.id]);

  const handleMoveDown = useCallback(() => {
    onMoveProvider?.(provider.id, "down");
  }, [onMoveProvider, provider.id]);

  return (
    <div ref={setNodeRef} style={style}>
      <ProviderCard
        provider={provider}
        isCurrent={isCurrent}
        appId={appId}
        isInConfig={isInConfig}
        isOmo={isOmo}
        isOmoSlim={isOmoSlim}
        onSwitch={onSwitch}
        onEdit={onEdit}
        onDelete={onDelete}
        onRemoveFromConfig={onRemoveFromConfig}
        onDisableOmo={onDisableOmo}
        onDisableOmoSlim={onDisableOmoSlim}
        onDuplicate={onDuplicate}
        onConfigureUsage={handleConfigureUsage}
        onOpenWebsite={onOpenWebsite}
        onOpenTerminal={onOpenTerminal}
        onTest={onTest}
        isTesting={isTesting}
        isProxyRunning={isProxyRunning}
        isProxyTakeover={isProxyTakeover}
        dragHandleProps={dragHandleProps}
        isAutoFailoverEnabled={isAutoFailoverEnabled}
        failoverPriority={failoverPriority}
        isInFailoverQueue={isInFailoverQueue}
        onToggleFailover={onToggleFailover ? handleToggleFailover : undefined}
        activeProviderId={activeProviderId}
        // OpenClaw: default model
        isDefaultModel={isDefaultModel}
        isRemovalProtected={isRemovalProtected}
        isStateChangeProtected={isStateChangeProtected}
        onSetAsDefault={onSetAsDefault ? handleSetAsDefault : undefined}
        onMoveUp={handleMoveUp}
        onMoveDown={handleMoveDown}
        canMoveUp={canMoveUp}
        canMoveDown={canMoveDown}
        health={health}
        disableHealthPolling={true}
      />
    </div>
  );
});
