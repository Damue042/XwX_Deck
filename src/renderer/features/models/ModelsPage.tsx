import { ProviderExtras } from '@/edition';
import { GatewayClientModels } from './GatewayClientModels';
import { t, getLanguage, useLanguage } from '@/lib/i18n';
import { ProviderPicker, providerLabel } from './ProviderPicker';
import { OfficialChatgptAccount } from './OfficialChatgptAccount';
import { KeyRound, Plus, SlidersHorizontal } from 'lucide-react';
import { HoverTip } from '@/components/ui/help-label';
import type { ChoiceFooterAction } from '@/components/ui/choice-select';
import { isLocalProvider } from '../../../shared/officialProviders';
import { CLIENT_DOWNLOADS, MODEL_CLIENT_ADDED_EVENT, canonicalModelClient, modelClientRoute, normalizeModelClients, supportsModelManagement, type DownloadClientId } from '../../../shared/clientDownloads';
import { Tabs, TabsPanel } from '@/components/ui/tabs';
import { Button } from '@/components/ui/button';
import { Group } from '@/components/ui/group';
import { OverflowTabs } from '@/components/ui/overflow-tabs';
import { usePageScroll } from '@/lib/usePageScroll';
import * as React from 'react';
import type {
  ClaudeModelSettings,
  CodexConfigSnapshot,
  CodexEnhancementsSnapshot,
  ModelCatalogEntry,
} from '@/bridge/types';
import { useBridge } from '@/bridge/store';
import { clearLifecycleNotice, closeToast, openBackups, openConfiguration, openProviderSettings, REPAIR_CODEX_CONFIG_EVENT, RESTORE_CLIENT_CONFIG_EVENT, runNoticeAction, showErrorToast, showToast } from '@/lib/toast';
import { normalizeErrorMessage } from '../../../shared/errors';
import { CODEX_CATALOG_RESTART_NOTE } from '../../../shared/lifecycleNotice';
import { modelCatalogFailureMessage } from '../../../shared/modelCatalogError';
import { waitForModelCatalog } from '../../../shared/modelCatalogWait';
import { useConfirm } from '@/components/ui/confirm-dialog';
import { codexModelCatalog, ModelPicker, type ModelPickerNote } from './ModelPicker';
import { isClaudeDesktopCompatibleModelId } from '../../../shared/claudeDesktopModelId';
import { CodexEnhancements } from './CodexEnhancements';
import { ClaudeEnhancements } from './ClaudeEnhancements';
import { isKnownNonConversationalModel, isOfficialCodexModelId, providerRequiresTrace, resolveClaudeModelProtocol, routeTraceNotice, snapshotRouteRequirement } from '../../../shared/codex-protocol-policy';
import {
  CODEX_EXTENDED_CONTEXT_WINDOW,
  CODEX_STANDARD_LONG_CONTEXT_WINDOW,
  codexContextVariants,
  codexDefaultContextWindow,
  formatContextWindow,
  type CodexContextVariant
} from '../../../shared/codexContextVariants';

type ClientTab = 'claude' | 'codex';
const CLAUDE_DESKTOP_TRACE_TOAST_ID = 'claude-desktop-needs-trace';
const MODEL_TRACE_TOAST_ID = 'model-trace-prerequisite';
type ClaudeRole = keyof ClaudeModelSettings;

interface Props {
  readonly active: boolean;
}

const CLAUDE_ROLES: Array<{ key: ClaudeRole; label: string }> = [
  { key: 'fable', label: 'Fable' },
  { key: 'opus', label: 'Opus' },
  { key: 'sonnet', label: 'Sonnet' },
  { key: 'haiku', label: 'Haiku' },
];

type ModelReadOutcome = 'ready' | 'superseded' | 'failed';
type ScopedModelRead = { providerId: string | null; generation: number; promise: Promise<ModelReadOutcome>; reportFailure?: () => void };
type PendingProviderChoice = { providerId: string | null; previousId: string | null };

function supersededProviderChoice(choice: PendingProviderChoice | undefined, activeId: string | null): boolean {
  return !!choice && activeId !== choice.previousId && activeId !== choice.providerId;
}

const EXTERNAL_CODEX_CATALOG_DESCRIPTION = '检测到外部连接配置';

function providerFailureAction(error: unknown, providerId: string | null, retryLabel: string, retry: () => void): React.ComponentPropsWithoutRef<'button'> {
  if (providerId && normalizeErrorMessage(error).includes(t('请先保存服务地址和密钥'))) {
    return { type: 'button', children: t('去配置'), onClick: () => openProviderSettings(providerId, { stayOnPage: true }) };
  }
  return { type: 'button', children: retryLabel, onClick: retry };
}

export function ModelsPage({ active }: Props): React.ReactElement {
  useLanguage();
  const bridge = useBridge();
  const confirm = useConfirm();
  const [selectedClient, setSelectedClient] = React.useState<DownloadClientId>('claude');
  const page = React.useRef<HTMLElement>(null);
  usePageScroll(page, selectedClient, active);
  const shownClients = normalizeModelClients(bridge.modelClients).filter(supportsModelManagement);
  const singleClient = shownClients.length === 1;
  const singleClientPanelProps = singleClient
    ? { role: 'region' as const, 'aria-labelledby': 'models-single-client', tabIndex: -1 }
    : {};
  const clientRoute = modelClientRoute(selectedClient);
  const activeTab: ClientTab = clientRoute ?? 'claude';
  const clientActive = active && clientRoute !== null && shownClients.includes(selectedClient);
  const addedClients = shownClients.filter(id => modelClientRoute(id) === null);
  React.useEffect(() => {
    if (!shownClients.includes(selectedClient) && shownClients.length) setSelectedClient(shownClients[0]);
  }, [bridge.modelClients, selectedClient]);
  React.useEffect(() => {
    const selectClient = (event: Event) => {
      const id = (event as CustomEvent<DownloadClientId>).detail;
      if (!CLIENT_DOWNLOADS.some(client => client.id === id)) return;
      setSelectedClient(canonicalModelClient(id));
      window.dispatchEvent(new CustomEvent('xwxdeck:navigate', { detail: 'models' }));
    };
    window.addEventListener(MODEL_CLIENT_ADDED_EVENT, selectClient);
    window.addEventListener('xwxdeck:select-model-client', selectClient);
    return () => {
      window.removeEventListener(MODEL_CLIENT_ADDED_EVENT, selectClient);
      window.removeEventListener('xwxdeck:select-model-client', selectClient);
    };
  }, []);
  const [claudeModels, setClaudeModels] = React.useState<ClaudeModelSettings | null>(bridge.claudeModels);
  const [codexConfig, setCodexConfig] = React.useState<CodexConfigSnapshot | null>(bridge.codexConfig);
  const [enhancements, setEnhancements] = React.useState<CodexEnhancementsSnapshot | null>(bridge.codexEnhancements);
  const [enhancementsLoadFailed, setEnhancementsLoadFailed] = React.useState(false);
  const [enhancementsRetry, retryEnhancements] = React.useReducer((value: number) => value + 1, 0);
  const [claudeDesktopSync, setClaudeDesktopSync] = React.useState(bridge.claudeDesktopSync);
  const [catalog, setCatalog] = React.useState<readonly ModelCatalogEntry[]>(bridge.modelCatalog);
  const codexCatalogRef = React.useRef(catalog);
  codexCatalogRef.current = catalog;
  const [claudeProviderCatalog, setClaudeProviderCatalog] = React.useState<readonly ModelCatalogEntry[]>([]);
  const [refreshingCodexCatalog, setRefreshingCodexCatalog] = React.useState(false);
  const [refreshingClaudeCatalog, setRefreshingClaudeCatalog] = React.useState(false);
  const claudeOperationRef = React.useRef(false);
  const [busyClaude, setBusyClaude] = React.useState(false);
  const [busyCodex, setBusyCodex] = React.useState(false);
  const codexOperationRef = React.useRef(false);
  const providerSwitchGeneration = React.useRef({ codex: 0, claude: 0 });
  const [providerChoice, setProviderChoice] = React.useState<Partial<Record<ClientTab, PendingProviderChoice>>>({});
  const activeCodexProvider = bridge.providers?.active.codex ?? null;
  const activeClaudeProvider = bridge.providers?.active.claude ?? null;
  const codexSuperseded = supersededProviderChoice(providerChoice.codex, activeCodexProvider);
  const claudeSuperseded = supersededProviderChoice(providerChoice.claude, activeClaudeProvider);
  const codexProviderId = providerChoice.codex && !codexSuperseded ? providerChoice.codex.providerId : activeCodexProvider;
  const claudeProviderId = providerChoice.claude && !claudeSuperseded ? providerChoice.claude.providerId : activeClaudeProvider;
  const providerRegistry = React.useRef(bridge.providers);
  providerRegistry.current = bridge.providers;
  React.useEffect(() => {
    setProviderChoice(previous => {
      const codex = supersededProviderChoice(previous.codex, activeCodexProvider) ? undefined : previous.codex;
      const claude = supersededProviderChoice(previous.claude, activeClaudeProvider) ? undefined : previous.claude;
      return codex === previous.codex && claude === previous.claude ? previous : { codex, claude };
    });
  }, [activeCodexProvider, activeClaudeProvider]);
  const claudeCatalogRequest = React.useRef(0);
  const codexCatalogRequest = React.useRef(0);
  const repairingCodexRef = React.useRef(false);
  const visibleClient = React.useRef<ClientTab | null>(null);
  visibleClient.current = clientActive ? activeTab : null;
  const currentProviderIds = React.useRef({ codex: codexProviderId, claude: claudeProviderId });
  currentProviderIds.current = { codex: codexProviderId, claude: claudeProviderId };
  const selectionReadRequest = React.useRef({ codex: 0, claude: 0 });
  const latestCatalogRead = React.useRef<Partial<Record<ClientTab, ScopedModelRead>>>({});
  const latestSelectionRead = React.useRef<Partial<Record<ClientTab, ScopedModelRead>>>({});
  const unsavedClaudeModels = React.useRef<Partial<ClaudeModelSettings>>({});
  const unsavedCodexChoice = React.useRef<{ providerId: string | null; config: CodexConfigSnapshot } | null>(null);
  // Model values use the guarded reads below. Unscoped store/bootstrap reads
  // cannot identify which provider or user action they preceded.
  React.useEffect(() => { if (bridge.codexEnhancements) setEnhancements(bridge.codexEnhancements); }, [bridge.codexEnhancements]);
  React.useEffect(() => { if (bridge.claudeDesktopSync) setClaudeDesktopSync(bridge.claudeDesktopSync); }, [bridge.claudeDesktopSync]);

  // A failed bootstrap read must recover on page entry or after config repair.
  // Keep this independent of provider writes and their foreground wait budget.
  React.useEffect(() => {
    if (!clientActive || activeTab !== 'codex' || enhancements) return;
    let current = true;
    setEnhancementsLoadFailed(false);
    void bridge.api.getCodexEnhancements().then(value => {
      if (!current) return;
      setEnhancements(value);
      bridge.patch({ codexEnhancements: value });
    }).catch(() => { if (current) setEnhancementsLoadFailed(true); });
    return () => { current = false; };
  }, [clientActive, activeTab, enhancements, enhancementsRetry, bridge.api, bridge.patch, bridge.codexConfig]);

  // Re-entering the page reads current settings, without allowing a read that
  // started before a user action to replace that action's result.
  const refreshModelSelection = React.useCallback(async (client: ClientTab, providerId: string | null): Promise<ModelReadOutcome> => {
    const request = ++selectionReadRequest.current[client];
    const generation = providerSwitchGeneration.current[client];
    const isCurrent = () => generation === providerSwitchGeneration.current[client]
      && request === selectionReadRequest.current[client]
      && currentProviderIds.current[client] === providerId;
    const promise = (async (): Promise<ModelReadOutcome> => {
      try {
        if (client === 'claude') {
          const models = await bridge.api.getClaudeModels();
          if (isCurrent()) { setClaudeModels({ ...models, ...unsavedClaudeModels.current }); bridge.patch({ claudeModels: models }); }
        } else {
          const config = await bridge.api.getCodexConfig();
          if (isCurrent()) {
            const pending = unsavedCodexChoice.current;
            setCodexConfig(pending?.providerId === providerId ? pending.config : config);
            bridge.patch({ codexConfig: config });
          }
        }
        return isCurrent() ? 'ready' : 'superseded';
      } catch (error) {
        if (!isCurrent()) return 'superseded';
        if (visibleClient.current === client) showErrorToast(t('模型配置暂未读取，服务选择保留'), error, undefined, {
          actionProps: { type: 'button', children: t('重试'), onClick: () => {
            if (isCurrent()) void refreshModelSelection(client, providerId);
          } }
        });
        return 'failed';
      }
    })();
    latestSelectionRead.current[client] = { providerId, generation, promise };
    return promise;
  }, [bridge.api, bridge.patch]);
  async function settleModelReadOutcome(reads: React.RefObject<Partial<Record<ClientTab, ScopedModelRead>>>, client: ClientTab, providerId: string | null, generation: number, initialRead: Promise<ModelReadOutcome>): Promise<ModelReadOutcome> {
    let read = initialRead;
    let outcome = await read;
    while (outcome === 'superseded' && generation === providerSwitchGeneration.current[client]) {
      const latest = reads.current[client];
      if (!latest || latest.providerId !== providerId || latest.generation !== generation || latest.promise === read) break;
      read = latest.promise;
      outcome = await read;
    }
    if (outcome === 'failed' && generation === providerSwitchGeneration.current[client]) reads.current[client]?.reportFailure?.();
    return outcome;
  }
  React.useEffect(() => {
    const refresh = () => {
      if (document.documentElement.dataset.nativeWindowActive === 'false') return;
      const client = visibleClient.current;
      if (!client) return;
      const writing = client === 'claude' ? claudeOperationRef.current : codexOperationRef.current;
      if (!writing) void refreshModelSelection(client, currentProviderIds.current[client]);
    };
    const visibilityChanged = () => { if (!document.hidden) refresh(); };
    window.addEventListener('focus', refresh);
    window.addEventListener('xwx:native-window-focus', refresh);
    document.addEventListener('visibilitychange', visibilityChanged);
    return () => {
      window.removeEventListener('focus', refresh);
      window.removeEventListener('xwx:native-window-focus', refresh);
      document.removeEventListener('visibilitychange', visibilityChanged);
    };
  }, [refreshModelSelection]);
  React.useEffect(() => {
    const client = activeTab;
    const providerId = client === 'claude' ? claudeProviderId : codexProviderId;
    const writing = client === 'claude' ? claudeOperationRef.current : codexOperationRef.current;
    if (clientActive && !writing && bridge.providers?.active[client] === providerId) {
      void refreshModelSelection(client, providerId);
    }
  }, [clientActive, activeTab, claudeProviderId, codexProviderId, bridge.providers, refreshModelSelection]);

  const repairCodexConfig = React.useCallback(async () => {
    if (repairingCodexRef.current) return;
    const requestedAt = providerSwitchGeneration.current.codex;
    if (!await confirm({
      title: t('修复 ChatGPT 配置？'),
      body: t('会先备份原 config.toml，再根据模型页已保存的服务和模型生成最小可用配置，并验证修复结果。'),
      confirmText: t('备份并修复')
    }) || requestedAt !== providerSwitchGeneration.current.codex) return;
    const generation = ++providerSwitchGeneration.current.codex;
    const isCurrent = () => generation === providerSwitchGeneration.current.codex;
    repairingCodexRef.current = true;
    codexOperationRef.current = true;
    setBusyCodex(true);
    showToast(t('正在修复 ChatGPT 配置…'), 'info');
    let result: Awaited<ReturnType<typeof bridge.api.repairInvalidCodexConfiguration>> | undefined;
    try {
      result = await bridge.api.repairInvalidCodexConfiguration();
      const backupPath = result.backupPath;
      const backupAction = { children: t('查看备份'), onClick: () => openBackups(backupPath) };
      if (!isCurrent()) return;
      const [config, providers, runtime] = await Promise.all([
        bridge.api.getCodexConfig(),
        bridge.api.getProviders(),
        bridge.api.getState()
      ]);
      if (!isCurrent()) return;
      setCodexConfig(config);
      bridge.patch({ codexConfig: config, providers, runtime });
      clearLifecycleNotice();
      if (result.conflicts.length) {
        showToast('ChatGPT 配置已修复，部分选择未恢复', 'warning', undefined, {
          actionProps: backupAction,
          diagnostic: true,
          description: result.conflicts.join('；')
        });
      } else {
        showToast(runtime.chatGptRestartRecommended
          ? t('ChatGPT 配置已修复，重启后生效')
          : result.mode === 'compatible' ? t('ChatGPT 配置已修复') : t('ChatGPT 官方配置已修复'), 'success', undefined, { actionProps: backupAction });
      }
    } catch (error) {
      if (!isCurrent()) return;
      if (result) {
        showToast('ChatGPT 配置已写入并验证，页面状态暂未刷新', 'warning', undefined, {
          diagnostic: true,
          description: result.conflicts.length
            ? result.conflicts.join('；')
            : '重新打开模型页查看；正在运行的 ChatGPT 可能需要重启。'
        });
      } else {
        showErrorToast(t('修复 ChatGPT 配置失败'), error, undefined, {
          actionProps: { type: 'button', children: t('修复'), onClick: () => void repairCodexConfig() }
        });
      }
    } finally {
      repairingCodexRef.current = false;
      if (isCurrent()) { codexOperationRef.current = false; setBusyCodex(false); }
    }
  }, [bridge.api, bridge.patch, confirm]);
  React.useEffect(() => {
    const handle = () => { void repairCodexConfig(); };
    window.addEventListener(REPAIR_CODEX_CONFIG_EVENT, handle);
    return () => window.removeEventListener(REPAIR_CODEX_CONFIG_EVENT, handle);
  }, [repairCodexConfig]);

  const loadCodexCatalog = React.useCallback(async (refresh: boolean, notify: boolean, providerId = codexProviderId, backgroundRefresh = true): Promise<ModelReadOutcome> => {
    const request = ++codexCatalogRequest.current;
    const generation = providerSwitchGeneration.current.codex;
    const isCurrent = () => generation === providerSwitchGeneration.current.codex && request === codexCatalogRequest.current && currentProviderIds.current.codex === providerId;
    setRefreshingCodexCatalog(true);
    const finishRefresh = () => { if (isCurrent()) setRefreshingCodexCatalog(false); };
    const publish = (list: readonly ModelCatalogEntry[]) => {
      if (!isCurrent()) return false;
      codexCatalogRef.current = list;
      setCatalog(list);
      bridge.patch({ modelCatalog: list });
      return true;
    };
    let reported = false, failure: unknown;
    const reportFailure = (error: unknown, background = false, foreground = false) => {
      if (reported) return;
      if (!isCurrent() || /服务连接已变化/.test(normalizeErrorMessage(error))) return;
      if ((notify || foreground) && visibleClient.current === 'codex') {
        reported = true;
        showToast(
        background ? t('模型列表刷新失败，已保留原列表') : t('模型列表未加载'), 'warning', undefined, {
          description: modelCatalogFailureMessage(error),
          actionProps: providerFailureAction(error, providerId, t('重试列表'), () => {
            if (!isCurrent()) return;
            closeToast();
            void loadCodexCatalog(true, true, providerId);
          })
        }
        );
      }
    };
    const promise = (async (): Promise<ModelReadOutcome> => {
      let backgroundStarted = false;
      try {
        const list = await bridge.api.fetchModels({ source: 'active', refresh, expectedProviderId: providerId });
        if (!publish(list)) return 'superseded';
        if (!refresh && providerId && backgroundRefresh) {
          backgroundStarted = true;
          // Capability enrichment is background work, outside the loading deadline.
          void bridge.api.fetchModels({ source: 'active', refresh: true, expectedProviderId: providerId })
            .then(publish).catch(error => {
              // Let the switch-completed notice finish before reporting a fast failure.
              setTimeout(() => reportFailure(error, true), 0);
            }).finally(finishRefresh);
        }
        return 'ready';
      } catch (error) {
        if (!isCurrent()) return 'superseded';
        failure = error; reportFailure(error);
        return 'failed';
      } finally {
        if (!backgroundStarted) finishRefresh();
      }
    })();
    latestCatalogRead.current.codex = { providerId, generation, promise, reportFailure: () => reportFailure(failure, false, true) };
    return promise;
  }, [bridge.api, bridge.patch, codexProviderId]);

  const loadClaudeCatalog = React.useCallback(async (providerId: string | null, notify: boolean, refresh = false, backgroundRefresh = true): Promise<ModelReadOutcome> => {
    const request = ++claudeCatalogRequest.current;
    const generation = providerSwitchGeneration.current.claude;
    const isCurrent = () => generation === providerSwitchGeneration.current.claude && request === claudeCatalogRequest.current && currentProviderIds.current.claude === providerId;
    const finishRefresh = () => { if (isCurrent()) setRefreshingClaudeCatalog(false); };
    const publish = (list: readonly ModelCatalogEntry[]) => {
      if (!isCurrent()) return false;
      setClaudeProviderCatalog(list);
      return true;
    };
    let reported = false, failure: unknown;
    const reportFailure = (error: unknown, background = false, foreground = false) => {
      if (reported) return;
      if (!isCurrent()) return;
      if ((notify || foreground) && visibleClient.current === 'claude') {
        reported = true;
        showToast(
        background ? t('模型列表刷新失败，已保留原列表') : t('模型列表未加载'), 'warning', undefined, {
          description: modelCatalogFailureMessage(error),
          actionProps: providerFailureAction(error, providerId, t('重试列表'), () => {
            if (!isCurrent()) return;
            closeToast();
            void loadClaudeCatalog(providerId, true, true);
          })
        }
        );
      }
    };
    if (!providerId) {
      setClaudeProviderCatalog([]);
      setRefreshingClaudeCatalog(false);
      const ready = Promise.resolve<ModelReadOutcome>('ready');
      latestCatalogRead.current.claude = { providerId, generation, promise: ready };
      return ready;
    }
    setRefreshingClaudeCatalog(true);
    const promise = (async (): Promise<ModelReadOutcome> => {
      let backgroundStarted = false;
      try {
        const list = await bridge.api.fetchProviderModels({ providerId, refresh });
        if (!publish(list)) return 'superseded';
        if (!refresh && backgroundRefresh) {
          backgroundStarted = true;
          // Show the cache immediately, then discover newly published models.
          void bridge.api.fetchProviderModels({ providerId, refresh: true })
            .then(publish).catch(error => {
              setTimeout(() => reportFailure(error, true), 0);
            }).finally(finishRefresh);
        }
        return 'ready';
      } catch (error) {
        if (!isCurrent()) return 'superseded';
        failure = error; reportFailure(error);
        return 'failed';
      } finally {
        if (!backgroundStarted) finishRefresh();
      }
    })();
    latestCatalogRead.current.claude = { providerId, generation, promise, reportFailure: () => reportFailure(failure, false, true) };
    return promise;
  }, [bridge.api]);

  const handleRefreshCodexCatalog = React.useCallback(() => {
    void loadCodexCatalog(true, true, currentProviderIds.current.codex, false);
  }, [loadCodexCatalog]);

  const handleRefreshClaudeCatalog = React.useCallback(() => {
    const providerId = currentProviderIds.current.claude;
    if (!providerId) return;
    void loadClaudeCatalog(providerId, true, true, false);
  }, [loadClaudeCatalog]);

  // A tab change does not change the target service. Keep its pending request
  // alive; otherwise returning during a switch can leave the list empty.
  React.useEffect(() => {
    const changed = () => {
      if (codexOperationRef.current || claudeOperationRef.current) return;
      void loadCodexCatalog(false, false, currentProviderIds.current.codex, false);
      void loadClaudeCatalog(currentProviderIds.current.claude, false, false, false);
    };
    window.addEventListener('xwxdeck:metadata-changed', changed);
    return () => window.removeEventListener('xwxdeck:metadata-changed', changed);
  }, [loadCodexCatalog, loadClaudeCatalog]);

  React.useEffect(() => {
    if (clientActive && activeTab === 'codex' && !codexOperationRef.current) void loadCodexCatalog(false, true);
  }, [loadCodexCatalog, clientActive, activeTab]);

  React.useEffect(() => {
    if (clientActive && activeTab === 'claude' && !claudeOperationRef.current) void loadClaudeCatalog(claudeProviderId, true);
  }, [loadClaudeCatalog, claudeProviderId, clientActive, activeTab]);
  React.useEffect(() => () => {
    codexCatalogRequest.current += 1;
    claudeCatalogRequest.current += 1;
    providerSwitchGeneration.current.codex += 1;
    providerSwitchGeneration.current.claude += 1;
  }, []);

  const configuredCodexModel = codexProviderId ? codexConfig?.compatible.model : codexConfig?.officialModel;
  const codexCatalog = React.useMemo(() => codexModelCatalog(catalog, configuredCodexModel),
    [catalog, configuredCodexModel, getLanguage()]);

  // Models come from the selected connection's catalog. Its declared protocol
  // and adapter decide whether local Gateway conversion is needed.
  const selectedClaudeProvider = bridge.providers?.connections.find(provider => provider.id === claudeProviderId);
  const claudeProviderAdapter = selectedClaudeProvider?.adapter;
  const claudeBridgedIds = React.useMemo(() => new Set(claudeProviderCatalog.filter(m => {
    const protocol = resolveClaudeModelProtocol({ adapter: claudeProviderAdapter }, m);
    return protocol === 'responses' || protocol === 'chat-completions' || protocol === 'gemini';
  }).map(m => m.id)), [claudeProviderCatalog, claudeProviderAdapter]);
  const claudeCatalog = React.useMemo(() => {
    const byId = new Map(claudeProviderCatalog.filter(m =>
      resolveClaudeModelProtocol({ adapter: claudeProviderAdapter }, m) !== undefined
    ).map(model => [model.id, model]));
    for (const id of Object.values(claudeModels ?? {})) {
      if (id && !isKnownNonConversationalModel(id) && !byId.has(id)) {
        byId.set(id, { id, vendor: t('已配置'), protocols: [], clients: [] });
      }
    }
    return [...byId.values()];
  }, [claudeProviderCatalog, claudeProviderAdapter, claudeModels, getLanguage()]);
  const activeCodexCatalog = React.useMemo(() => (
    codexProviderId
      ? codexCatalog
      : codexCatalog.filter(model => isOfficialCodexModelId(model.id))
  ), [codexCatalog, codexProviderId]);
  const codexChoices = React.useMemo(() => {
    const choices = activeCodexCatalog.flatMap(model => {
      const variants = codexContextVariants(model);
      const multiVariant = variants.length > 1;
      const defaultWindow = codexDefaultContextWindow(model);
      return variants.map(variant => {
        const effectiveWindow = variant.contextWindow
          ?? defaultWindow
          ?? (multiVariant && variant.label === model.id ? undefined : CODEX_STANDARD_LONG_CONTEXT_WINDOW);
        const variantContextRole: ModelCatalogEntry['variantContextRole'] = !multiVariant
          ? undefined
          : variant.contextWindow === CODEX_EXTENDED_CONTEXT_WINDOW
            ? 'extended'
            : 'recommended';
        return {
          variant,
          catalogEntry: {
            ...model,
            id: variant.label,
            ...(multiVariant && effectiveWindow ? { variantContextWindow: effectiveWindow } : {}),
            ...(variantContextRole ? { variantContextRole } : {}),
          },
        };
      });
    });
    const currentModelId = codexConfig
      ? codexProviderId ? codexConfig.compatible.model : codexConfig.officialModel
      : '';
    const currentWindow = codexConfig?.modelContextWindow;
    const currentModel = activeCodexCatalog.find(model => model.id === currentModelId);
    if (
      currentModel
      && Number.isSafeInteger(currentWindow)
      && (currentWindow ?? 0) > 0
      && !choices.some(choice => (
        choice.variant.modelId === currentModelId
        && choice.variant.contextWindow === currentWindow
      ))
    ) {
      choices.push({
        variant: {
          modelId: currentModelId,
          label: `${currentModelId}[${formatContextWindow(currentWindow!)}]`,
          contextWindow: currentWindow!
        },
        catalogEntry: {
          ...currentModel,
          id: `${currentModelId}[${formatContextWindow(currentWindow!)}]`,
          variantContextWindow: currentWindow!,
          variantContextRole: 'custom',
        }
      });
    }
    return choices;
  }, [activeCodexCatalog, codexConfig, codexProviderId]);
  const codexChoiceByLabel = React.useMemo(() => new Map(
    codexChoices.map(choice => [choice.variant.label, choice.variant] as const)
  ), [codexChoices]);
  const codexChoiceCatalog = React.useMemo(
    () => codexChoices.map(choice => choice.catalogEntry),
    [codexChoices]
  );

  const claudeDesktopSyncEnabled = claudeDesktopSync?.enabled === true;
  const claudeTraceEnabled = bridge.runtime?.tracingEnabled === true;
  const traceEnabledRef = React.useRef(claudeTraceEnabled);
  traceEnabledRef.current = claudeTraceEnabled;
  const runtimeRef = React.useRef(bridge.runtime);
  runtimeRef.current = bridge.runtime;
  const isClientTraceDisabled = React.useCallback((client: ClientTab): boolean => {
    const id = client === 'codex' ? 'codex-cli' : 'claude-cli';
    return runtimeRef.current?.clients?.some(row => row.id === id && !row.enabled) === true;
  }, []);
  const handleClaudeModelChange = React.useCallback(async (role: ClaudeRole, modelId: string) => {
    // Always accept the latest choice; the backend applies calls in order.
    const generation = ++providerSwitchGeneration.current.claude;
    claudeOperationRef.current = true; setBusyClaude(true);
    unsavedClaudeModels.current = { ...unsavedClaudeModels.current, [role]: modelId };
    setClaudeModels(previous => ({ fable: '', opus: '', sonnet: '', haiku: '', ...previous, [role]: modelId }));
    try {
      const updated = await bridge.api.updateClaudeModels({ [role]: modelId, expectedProviderId: claudeProviderId });
      if (generation !== providerSwitchGeneration.current.claude) return;
      delete unsavedClaudeModels.current[role];
      setClaudeModels({ ...updated, ...unsavedClaudeModels.current });
      bridge.patch({ claudeModels: updated });
      const traceOn = traceEnabledRef.current;
      const clientDisabled = isClientTraceDisabled('claude');
      const traceBlocked = !traceOn || clientDisabled;
      const actionLabel = !traceOn && clientDisabled ? t('开启并接入') : traceOn && clientDisabled ? t('开启 {0}', 'Claude') : t('开启 Trace');
      const subscriptionAuth = Boolean(selectedClaudeProvider?.subscriptionAccountId);
      if (traceBlocked && (claudeBridgedIds.has(modelId) || subscriptionAuth)) {
        const title = !traceOn && clientDisabled
          ? t('模型已保存，开启 Trace 并接入 {0} 后可用', 'Claude')
          : traceOn && clientDisabled
            ? t('模型已保存，在 Trace 中开启 {0} 后可用', 'Claude')
            : t('Claude 模型已保存');
        const description = claudeBridgedIds.has(modelId)
          ? t(traceOn && clientDisabled
            ? '此模型需要协议转换，在 Trace 中开启 Claude 后 Claude CLI 和 Claude Desktop 才能使用。'
            : '此模型需要协议转换，开启 Trace 后 Claude CLI 和 Claude Desktop 才能使用。')
          : t(traceOn && clientDisabled
            ? '此连接需要 Deck 提供认证，请在 Trace 中开启此客户端后使用。'
            : '此连接需要 Deck 提供认证，请开启 Trace 后使用。');
        showToast(title, 'info', CLAUDE_DESKTOP_TRACE_TOAST_ID, {
          description,
          actionProps: { type: 'button', children: actionLabel, onClick: () => runNoticeAction('start-trace', 'claude-cli') }
        });
      } else if (claudeDesktopSyncEnabled && traceBlocked && !isClaudeDesktopCompatibleModelId(modelId)) {
        // CLI uses the saved model now; Desktop lists it only while Trace forwards.
        const description = !traceOn && clientDisabled
          ? t('Claude CLI 立即生效；开启 Trace 并接入 Claude 后，Claude Desktop 才会显示此模型。')
          : traceOn && clientDisabled
            ? t('Claude CLI 立即生效；在 Trace 中开启 Claude 后，Claude Desktop 才会显示此模型。')
            : t('Claude CLI 立即生效；Claude Desktop 在 Trace 开启后才会显示此模型。');
        showToast(t('Claude 模型已保存'), 'info', CLAUDE_DESKTOP_TRACE_TOAST_ID, {
          description,
          actionProps: { type: 'button', children: actionLabel, onClick: () => runNoticeAction('start-trace', 'claude-cli') }
        });
      } else {
        closeToast(CLAUDE_DESKTOP_TRACE_TOAST_ID);
        showToast(t('Claude 模型已保存'), 'success');
      }
    } catch (error) {
      if (generation === providerSwitchGeneration.current.claude) showErrorToast(t('Claude 模型未完全写入，选择已保留'), error, undefined, {
        actionProps: { type: 'button', children: t('重试'), onClick: () => {
          if (generation === providerSwitchGeneration.current.claude && currentProviderIds.current.claude === claudeProviderId) void handleClaudeModelChange(role, modelId);
        } }
      });
    } finally {
      if (generation === providerSwitchGeneration.current.claude) { claudeOperationRef.current = false; setBusyClaude(false); }
    }
  }, [bridge.api, bridge.patch, claudeProviderId, claudeDesktopSyncEnabled, claudeTraceEnabled, claudeBridgedIds, isClientTraceDisabled, selectedClaudeProvider]);
  const claudeModelNote = React.useCallback((modelId: string): ModelPickerNote | undefined => (
    selectedClaudeProvider?.subscriptionAccountId
      ? { label: t('需 Trace'), hint: claudeTraceEnabled ? t('此连接由 Deck 提供认证，授权凭证保留在本机。') : t('此连接需要 Deck 提供认证，请开启 Trace 后使用。') }
      : claudeBridgedIds.has(modelId)
        ? { label: t('需 Trace'), hint: t('此模型与 Claude 使用的协议不同，需要开启 Trace 在本地转换请求。') }
        : claudeDesktopSyncEnabled && !isClaudeDesktopCompatibleModelId(modelId)
          ? { label: t('需 Trace'), hint: t('Claude CLI 可直接使用；Claude Desktop 需要开启 Trace 转换模型请求。') }
          : undefined
  ), [selectedClaudeProvider, claudeTraceEnabled, claudeDesktopSyncEnabled, claudeBridgedIds]);

  const handleProviderChange = async (client: ClientTab, providerId: string | null) => {
    const startedAt = Date.now();
    const generation = ++providerSwitchGeneration.current[client];
    const isLatestWrite = () => generation === providerSwitchGeneration.current[client];
    const isCurrent = () => isLatestWrite() && currentProviderIds.current[client] === providerId;
    const lock = client === 'codex' ? codexOperationRef : claudeOperationRef;
    const setBusy = client === 'codex' ? setBusyCodex : setBusyClaude;
    lock.current = true;
    setBusy(true);
    currentProviderIds.current[client] = providerId;
    const previousId = providerRegistry.current?.active[client] ?? null;
    setProviderChoice(previous => ({ ...previous, [client]: { providerId, previousId } }));
    if (client === 'codex') {
      unsavedCodexChoice.current = null;
      codexCatalogRequest.current += 1;
      setRefreshingCodexCatalog(false);
      setCatalog([]);
      setCodexConfig(null);
    } else {
      claudeCatalogRequest.current += 1;
      setRefreshingClaudeCatalog(false);
      setClaudeProviderCatalog([]);
      unsavedClaudeModels.current = {};
      setClaudeModels(bridge.providers?.connections.find(provider => provider.id === providerId)?.claudeModels ?? null);
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      timer = setTimeout(() => {
        if (!isLatestWrite()) return;
        lock.current = false; setBusy(false);
        if (isCurrent()) showToast(t('仍在写入，可继续操作'), 'info');
      }, 2_000);
      const providers = await bridge.api.switchClientProvider({ client, providerId });
      if (!isCurrent()) return;
      clearTimeout(timer);
      lock.current = false;
      setBusy(false);
      bridge.patch({ providers });
      setProviderChoice(previous => ({ ...previous, [client]: undefined }));
      // Saving a service does not resolve unrelated Trace or settings failures.
      const modelRead = refreshModelSelection(client, providerId);
      if (client === 'claude') {
        void bridge.api.getClaudeEnvironmentOverrides().then(environment => {
          if (!isCurrent() || !environment.overrides.length) return;
          showToast(t('Claude 服务已保存，但环境变量可能覆盖它'), 'info', undefined, {
            description: environment.overrides.map(item => item.name).join('、')
          });
        }).catch(() => undefined);
      }
      const catalogRead = client === 'codex' ? loadCodexCatalog(false, true, providerId) : loadClaudeCatalog(providerId, true);
      const catalogResult = await waitForModelCatalog(settleModelReadOutcome(latestCatalogRead, client, providerId, generation, catalogRead).then(outcome => outcome === 'ready'), startedAt);
      const selectionRead = await settleModelReadOutcome(latestSelectionRead, client, providerId, generation, modelRead);
      if (!isCurrent()) return;
      // A newer read of the same service may supersede this one. Only a real
      // read failure suppresses the committed service's success notice.
      // The loader already offered a specific retry/configuration action.
      if (selectionRead === 'failed' || (catalogResult === 'failed' && !providers.warning)) return;
      let routeProviders = providers;
      const retainedCommitWarning = providers.tracePrerequisiteWarning === true
        || (providers.traceRequired && providers.tracePrerequisiteWarning === undefined) ? undefined : providers.warning;
      // Catalog loading can replace the capability facts used during the write.
      // Re-read the native route; never replace it with a UI protocol guess.
      if (catalogResult === 'ready' && typeof bridge.api.getProviders === 'function') {
        try {
          const fresh = await bridge.api.getProviders();
          if (!isCurrent()) return;
          routeProviders = fresh;
          bridge.patch({ providers: fresh });
          if (fresh.selected && fresh.selected[client] !== providerId) return;
        } catch (error) {
          if (!isCurrent()) return;
          const retryRouteRead = async () => {
            try {
              const fresh = await bridge.api.getProviders();
              if (!isCurrent()) return;
              if (fresh.selected && fresh.selected[client] !== providerId) return;
              bridge.patch({ providers: fresh });
              const selection = await refreshModelSelection(client, providerId);
              if (isCurrent() && selection === 'ready') showToast(t('连接方式已读取'), 'success', undefined, { description: retainedCommitWarning });
            } catch (retryError) {
              if (isCurrent()) reportRouteReadFailure(retryError);
            }
          };
          const reportRouteReadFailure = (failure: unknown) => showErrorToast(t('服务已保存，连接方式暂未读取'),
            retainedCommitWarning ? new Error(`${retainedCommitWarning}\n${normalizeErrorMessage(failure)}`) : failure, undefined, {
            actionProps: { type: 'button', children: t('重试读取'), onClick: () => void retryRouteRead() }
          });
          reportRouteReadFailure(error);
          return;
        }
      }
      const selectedProvider = routeProviders.connections.find(provider => provider.id === providerId);
      const candidateRoute = selectedProvider?.clientRoutes?.[client];
      const route = candidateRoute && (client !== 'codex' || candidateRoute.model === selectedProvider?.codexModel) ? candidateRoute : undefined;
      if (candidateRoute && !route) {
        const reportPendingRoute = () => showToast(t('服务已保存，连接方式仍在更新'), 'info', undefined, {
          description: [retainedCommitWarning, t('模型与连接方式尚未对应，请刷新后再使用。')].filter(Boolean).join('\n'),
          actionProps: { type: 'button', children: t('重新读取'), onClick: () => void rereadRoute() }
        });
        const rereadRoute = async () => {
          try {
            const fresh = await bridge.api.getProviders();
            if (!isCurrent() || (fresh.selected && fresh.selected[client] !== providerId)) return;
            bridge.patch({ providers: fresh });
            const provider = fresh.connections.find(item => item.id === providerId);
            const currentRoute = provider?.clientRoutes?.[client];
            if (!currentRoute || (client === 'codex' && currentRoute.model !== provider?.codexModel)) { reportPendingRoute(); return; }
            const selection = await refreshModelSelection(client, providerId);
            if (isCurrent() && selection === 'ready') showToast(t('连接方式已读取'), 'success', undefined, { description: retainedCommitWarning });
          } catch (error) {
            if (isCurrent()) showErrorToast(t('服务已保存，连接方式暂未读取'),
              retainedCommitWarning ? new Error(`${retainedCommitWarning}\n${normalizeErrorMessage(error)}`) : error, undefined, {
                actionProps: { type: 'button', children: t('重新读取'), onClick: () => void rereadRoute() }
              });
          }
        };
        reportPendingRoute();
        return;
      }
      const traceOn = traceEnabledRef.current;
      const clientDisabled = isClientTraceDisabled(client);
      const clientLabel = client === 'codex' ? 'ChatGPT' : 'Claude';
      const runtimeClientId = client === 'codex' ? 'codex-cli' : 'claude-cli';
      const needsTrace = route ? route.traceRequired : client === 'codex' && selectedProvider && catalogResult === 'ready'
        ? !!selectedProvider.codexModel && providerRequiresTrace(selectedProvider, selectedProvider.codexModel, codexCatalogRef.current)
        : providers.traceRequired === true;
      const pendingTrace = needsTrace && (!traceOn || clientDisabled);
      const notice = routeTraceNotice(route, traceOn, !clientDisabled);
      const traceRequired = pendingTrace && (notice?.startTrace ?? true);
      const routingWarning = notice ? t(notice.description) : pendingTrace
        ? (traceOn
          ? t(selectedProvider?.subscriptionAccountId
            ? '此连接需要 Deck 提供认证，请在 Trace 中开启此客户端后使用。'
            : '此模型与客户端使用的协议不同，请在 Trace 中开启此客户端以在本地转换请求。')
          : providers.warning ?? t(selectedProvider?.subscriptionAccountId ? '此连接需要 Deck 提供认证，请开启 Trace 后使用。' : '此模型与 ChatGPT 使用的协议不同，需要开启 Trace 在本地转换请求。')) : undefined;
      const freshWarning = routeProviders.tracePrerequisiteWarning === true
        || (routeProviders.traceRequired && routeProviders.tracePrerequisiteWarning === undefined) ? undefined : routeProviders.warning;
      const warning = [...new Set([retainedCommitWarning, freshWarning, routingWarning].filter(Boolean))].join('\n') || undefined;
      const traceToastId = client === 'claude' ? CLAUDE_DESKTOP_TRACE_TOAST_ID : MODEL_TRACE_TOAST_ID;
      if (!traceRequired) closeToast(traceToastId);
      const traceTitle = !traceOn && clientDisabled
        ? t('服务已保存，开启 Trace 并接入 {0} 后可用', clientLabel)
        : traceOn && clientDisabled
          ? t('服务已保存，在 Trace 中开启 {0} 后可用', clientLabel)
          : t('服务已保存，开启 Trace 后可用');
      const traceActionLabel = !traceOn && clientDisabled
        ? t('开启并接入')
        : traceOn && clientDisabled
          ? t('开启 {0}', clientLabel)
          : t('开启 Trace');
      showToast(
        traceRequired ? traceTitle : providerId === null ? t('{0} 已切回官方连接', clientLabel) : t('模型服务已切换'),
        warning || catalogResult !== 'ready' ? 'info' : 'success',
        traceRequired ? traceToastId : undefined,
        {
          description: warning ?? (catalogResult === 'timeout'
            ? t('列表仍在加载，服务配置已保存，可继续操作。')
            : catalogResult === 'failed' ? t('模型列表暂未加载，可稍后重试。')
              : providerId === null ? t('已移除第三方中转配置，恢复官方默认连接')
                : client === 'codex' && selectedProvider && !selectedProvider.subscriptionAccountId ? t(CODEX_CATALOG_RESTART_NOTE)
                  : traceOn && !clientDisabled ? t('新请求使用所选服务，正在进行的回答继续完成。') : undefined),
          actionProps: traceRequired ? {
            type: 'button', children: traceActionLabel, onClick: () => runNoticeAction('start-trace', runtimeClientId)
          } : undefined
        },
      );
    } catch (error) {
      if (!isCurrent()) return;
      showErrorToast(t('目标服务未完全写入，选择已保留'), error, undefined, {
        actionProps: providerFailureAction(error, providerId, t('重试并修复'), () => {
          if (!isCurrent()) return;
          if (providerId !== null && !providerRegistry.current?.connections.some(provider => provider.id === providerId)) return;
          void handleProviderChange(client, providerId);
        })
      });
    } finally {
      if (timer) clearTimeout(timer);
      if (isLatestWrite()) { lock.current = false; setBusy(false); }
    }
  };

  React.useEffect(() => {
    const restore = (event: Event) => {
      const detail = (event as CustomEvent<string | { client: string; onComplete?: () => void }>).detail;
      const client = typeof detail === 'string' ? detail : detail?.client;
      if (client === 'claude' || client === 'codex') {
        void handleProviderChange(client, null).finally(() => {
          if (typeof detail === 'object') detail.onComplete?.();
        });
      }
    };
    window.addEventListener(RESTORE_CLIENT_CONFIG_EVENT, restore);
    return () => window.removeEventListener(RESTORE_CLIENT_CONFIG_EVENT, restore);
  }, [handleProviderChange]);

  const handleCodexModelChange = React.useCallback(async (selection: string) => {
    if (!codexConfig) return;
    codexOperationRef.current = true;
    setBusyCodex(true);
    const generation = ++providerSwitchGeneration.current.codex;
    const cfg = codexConfig;
    const provider = bridge.providers?.connections.find(item => item.id === codexProviderId);
    // The on-disk route can still be official while the selected subscription
    // awaits Trace. Write to the user's selected service, not that route.
    const mode = codexProviderId ? 'compatible' : 'official';
    const choice: CodexContextVariant = codexChoiceByLabel.get(selection) ?? {
      modelId: selection,
      label: selection,
      contextWindow: null
    };
    const modelId = choice.modelId;
    const desired: CodexConfigSnapshot = {
      ...cfg,
      officialModel: mode === 'official' ? modelId : cfg.officialModel,
      compatible: mode === 'compatible' ? { ...cfg.compatible, model: modelId } : cfg.compatible,
      modelContextWindow: choice.contextWindow ?? undefined,
    };
    unsavedCodexChoice.current = { providerId: codexProviderId, config: desired };
    setCodexConfig(desired);
    try {
      const saved = await bridge.api.updateCodexConfig({
        expectedProviderId: codexProviderId,
        mode,
        officialModel: mode === 'official' ? modelId : (cfg?.officialModel ?? modelId),
        compatibleModel: mode === 'compatible' ? modelId : (cfg?.compatible?.model ?? modelId),
        compatibleBaseUrl: provider?.baseUrl ?? cfg.compatible.baseUrl,
        compatibleBearerToken: provider?.bearerToken ?? cfg.compatible.bearerToken,
        modelContextWindow: choice.contextWindow,
      });
      if (generation !== providerSwitchGeneration.current.codex) return;
      const savedModel = codexProviderId ? saved.compatible.model : saved.officialModel;
      if (savedModel !== modelId || (saved.modelContextWindow ?? null) !== choice.contextWindow) {
        throw new Error(t('模型回读与选择不一致，请重试保存'));
      }
      unsavedCodexChoice.current = null;
      setCodexConfig(saved);
      bridge.patch({ codexConfig: saved });
      const traceOn = traceEnabledRef.current;
      const clientDisabled = isClientTraceDisabled('codex');
      const route = snapshotRouteRequirement(saved, modelId);
      const notice = routeTraceNotice(route, traceOn, !clientDisabled);
      const prerequisiteWarning = saved.tracePrerequisiteWarning === true
        || (saved.tracePrerequisiteWarning === undefined && saved.traceRequired === true);
      const otherWarning = prerequisiteWarning ? undefined : saved.warning;
      const needsTrace = route ? route.traceRequired : saved.traceRequired === true;
      const routeBlocked = needsTrace && (!traceOn || clientDisabled);
      const routeWarning = notice ? t(notice.description)
        : !route && routeBlocked
          ? (traceOn ? t('此模型需要通过 Trace 转发，请在 Trace 中开启 {0} 后使用。', 'ChatGPT') : saved.warning)
          : undefined;
      const warning = [...new Set([otherWarning, routeWarning].filter(Boolean))].join('\n') || undefined;
      const startTrace = routeBlocked && (notice?.startTrace ?? (!route && saved.traceRequired === true));
      if (!startTrace) closeToast(MODEL_TRACE_TOAST_ID);
      const traceTitle = !traceOn && clientDisabled
        ? t('模型已保存，开启 Trace 并接入 {0} 后可用', 'ChatGPT')
        : traceOn && clientDisabled
          ? t('模型已保存，在 Trace 中开启 {0} 后可用', 'ChatGPT')
          : t('模型已保存，开启 Trace 后可用');
      const traceActionLabel = !traceOn && clientDisabled
        ? t('开启并接入')
        : traceOn && clientDisabled
          ? t('开启 {0}', 'ChatGPT')
          : t('开启 Trace');
      // Keep unrelated recovery actions available beside the saved-model notice.
      if (warning) {
        showToast(startTrace ? traceTitle : t('模型选择已保存'), 'info', startTrace ? MODEL_TRACE_TOAST_ID : undefined, { description: warning,
          actionProps: startTrace ? { type: 'button', children: traceActionLabel, onClick: () => runNoticeAction('start-trace', 'codex-cli') } : undefined });
      } else if (saved.modelCatalogSource === 'external') {
        showToast(t('ChatGPT 模型可能未更新'), 'info', undefined, {
          description: EXTERNAL_CODEX_CATALOG_DESCRIPTION,
          timeout: 12_000
        });
      } else {
        const nativeOfficial = !codexProviderId || (route ? route.directSupported : bridge.providers?.connections.some(
          provider => provider.id === codexProviderId && !providerRequiresTrace(provider, modelId, activeCodexCatalog)
        ));
        if (nativeOfficial) showToast(choice.label, 'success', undefined, { description: t('模型选择已保存') });
        else showToast(t("已选择 {0}；协议由 XwX Deck 自动适配。", choice.label), 'success');
      }
    } catch (error) {
      if (generation === providerSwitchGeneration.current.codex) showErrorToast(t('ChatGPT 模型未完全写入，选择已保留'), error, undefined, {
        actionProps: { type: 'button', children: t('重试'), onClick: () => {
          if (generation === providerSwitchGeneration.current.codex && currentProviderIds.current.codex === codexProviderId) void handleCodexModelChange(selection);
        } }
      });
    } finally {
      if (generation === providerSwitchGeneration.current.codex) {
        codexOperationRef.current = false;
        setBusyCodex(false);
      }
    }
  }, [bridge.api, bridge.patch, bridge.providers, codexConfig, codexProviderId, codexChoiceByLabel, activeCodexCatalog]);

  const handleEnhancementsUpdate = React.useCallback(async (patch: Record<string, unknown>): Promise<CodexEnhancementsSnapshot> => {
    const { traceUsageOnly, clearTraceDetails, ...enhancementPatch } = patch;
    const updated = await bridge.api.updateCodexEnhancements(enhancementPatch);
    setEnhancements(updated);
    bridge.patch({ codexEnhancements: updated });
    if (typeof traceUsageOnly === 'boolean') {
      let runtime = await bridge.api.getState();
      if ((runtime.traceUsageOnly ?? runtime.traceWarningGB === 0) !== traceUsageOnly || clearTraceDetails === true) {
        runtime = await bridge.api.setTraceStoragePolicy({
          usageOnly: traceUsageOnly, ...(clearTraceDetails === true ? { clearDetails: true } : {})
        });
        bridge.patch({ runtime });
      }
      if (runtime.clients?.some(client => client.id === 'codex-cli' && !client.enabled)) {
        runtime = await bridge.api.toggleClient('codex-cli');
        bridge.patch({ runtime });
      }
      if (!runtime.tracingEnabled) runtime = await bridge.api.toggleTracing(true);
      bridge.patch({ runtime });
    }
    return updated;
  }, [bridge.api, bridge.patch]);

  const handleClaudeDesktopSyncUpdate = React.useCallback(async (enabled: boolean) => {
    const updated = await bridge.api.updateClaudeDesktopSync(enabled);
    setClaudeDesktopSync(updated);
    bridge.patch({ claudeDesktopSync: updated });
    return updated;
  }, [bridge.api, bridge.patch]);

  const codexModelId = codexConfig
    ? (codexProviderId ? codexConfig.compatible.model : codexConfig.officialModel)
    : '';
  const selectedCodexProvider = bridge.providers?.connections.find(
    provider => provider.id === codexProviderId
  );
  // Only mark routes that actually need Chat Completions or Messages conversion.
  const traceEnabled = bridge.runtime?.tracingEnabled === true;
  const activeCodexCatalogById = React.useMemo(
    () => new Map(activeCodexCatalog.map(item => [item.id, item] as const)),
    [activeCodexCatalog],
  );
  const codexModelNote = React.useCallback((label: string): ModelPickerNote | undefined => {
    // Official mode does not use third-party protocol conversion.
    if (!codexProviderId) return undefined;
    const modelId = codexChoiceByLabel.get(label)?.modelId ?? label;
    const catalogEntry = activeCodexCatalogById.get(modelId);
    if (catalogEntry?.configuredFallback || catalogEntry?.vendor === '已配置') {
      return {
        label: t('不在目录'),
        hint: t('这是上次选择的模型，当前服务目录未提供。可继续保留，或改选当前服务的模型。')
      };
    }
    const savedRoute = (selectedCodexProvider?.clientRoutes?.codex?.model === modelId ? selectedCodexProvider.clientRoutes.codex : undefined)
      ?? snapshotRouteRequirement(codexConfig ?? {}, modelId);
    if (savedRoute) {
      // Sign-in is an application setting, not a model capability badge.
      if (savedRoute.reason === 'preserve-official-login') return undefined;
      if (!savedRoute.traceRequired) return undefined;
      const notice = routeTraceNotice(savedRoute, false);
      if (notice) return { label: t(notice.label), hint: t(notice.description) };
    }
    if (!providerRequiresTrace(selectedCodexProvider ?? bridge.compatibleServiceConfig ?? undefined, modelId, activeCodexCatalog)) return undefined;
    if (selectedCodexProvider?.subscriptionAccountId && !selectedCodexProvider.codexNativeAuth) return { label: t('需 Trace'), hint: traceEnabled ? t('此连接由 Deck 提供认证，授权凭证保留在本机。') : t('此连接需要 Deck 提供认证，请开启 Trace 后使用。') };
    return { label: t('需 Trace'), hint: t('此模型与 ChatGPT 使用的协议不同，需要开启 Trace 在本地转换请求。') };
  }, [codexProviderId, codexChoiceByLabel, activeCodexCatalogById, codexConfig, selectedCodexProvider, bridge.compatibleServiceConfig, activeCodexCatalog, traceEnabled]);
  const codexModelValue = React.useMemo(() => {
    if (!codexModelId) return '';
    const variants = codexChoices
      .map(choice => choice.variant)
      .filter(variant => variant.modelId === codexModelId);
    if (!variants.length) return codexModelId;
    return variants.find(variant => variant.contextWindow === (codexConfig?.modelContextWindow ?? null))?.label
      ?? variants[0].label;
  }, [codexChoices, codexConfig?.modelContextWindow, codexModelId]);
  const canImport = !!bridge.api.previewConfigurationImport && !!bridge.api.importConfigurations;
  const claudeMissingKey = !!selectedClaudeProvider && !selectedClaudeProvider.subscriptionAccountId && !isLocalProvider(selectedClaudeProvider) && typeof selectedClaudeProvider.bearerToken === 'string' && !selectedClaudeProvider.bearerToken.trim();
  const codexMissingKey = !!selectedCodexProvider && !selectedCodexProvider.subscriptionAccountId && !isLocalProvider(selectedCodexProvider) && typeof selectedCodexProvider.bearerToken === 'string' && !selectedCodexProvider.bearerToken.trim();
  const claudeModelFooter = React.useMemo<readonly ChoiceFooterAction[] | undefined>(() => (
    claudeMissingKey && selectedClaudeProvider
      ? [{
          id: 'configure-provider-key',
          label: t('去配置密钥'),
          icon: <KeyRound size={14} aria-hidden="true" />,
          onClick: trigger => openProviderSettings(selectedClaudeProvider.id, { stayOnPage: true, trigger }),
        }]
      : undefined
  ), [claudeMissingKey, selectedClaudeProvider, getLanguage()]);
  const codexModelFooter = React.useMemo<readonly ChoiceFooterAction[] | undefined>(() => (
    codexMissingKey && selectedCodexProvider
      ? [{
          id: 'configure-provider-key',
          label: t('去配置密钥'),
          icon: <KeyRound size={14} aria-hidden="true" />,
          onClick: trigger => openProviderSettings(selectedCodexProvider.id, { stayOnPage: true, trigger }),
        }]
      : undefined
  ), [codexMissingKey, selectedCodexProvider, getLanguage()]);

  return (
    <section
      className={`page${active ? ' current' : ''}`}
      ref={page}
      id="page-models"
      aria-label={t("模型")}
      inert={active ? undefined : true}
    >
      <div className="page-inner">
        <div className="page-head"><h1>{t("模型")}</h1></div>

        <Tabs value={shownClients.includes(selectedClient) ? selectedClient : null} onValueChange={value => { if (value) setSelectedClient(value as DownloadClientId); }}>
          <div className="models-switch">
            {shownClients.length > 1 ? <OverflowTabs label={t('客户端')} value={selectedClient}
              items={shownClients.map(id => ({ id, label: CLIENT_DOWNLOADS.find(client => client.id === id)?.label ?? id }))}
              action={{ id: 'addModelClient', label: t('添加客户端'), iconOnly: true, className: 'models-manage-clients', onClick: trigger => openConfiguration(trigger, 'clients') }}
              onSelect={id => setSelectedClient(id as DownloadClientId)} tabId={id => `client-tab-${id}`} tabData="data-client-tab" /> : singleClient ? <div className="model-single-client-row"><span className="model-client-name" id="models-single-client">{CLIENT_DOWNLOADS.find(client => client.id === shownClients[0])?.label}</span><HoverTip content={t('添加客户端')}><Button id="addModelClient" variant="ghost" size="icon" type="button" className="model-client-add models-manage-clients" aria-label={t('添加客户端')} onClick={event => openConfiguration(event.currentTarget, 'clients')}><Plus size={15} aria-hidden="true" /></Button></HoverTip></div> : null}
            <Group className="models-switch-actions" aria-label={t("配置管理")}>
              <Button variant="ghost" className="models-my-configurations" onClick={event => openConfiguration(event.currentTarget, 'saved')}><SlidersHorizontal size={14} strokeWidth={1.6} aria-hidden="true" />{t('我的配置')}</Button>
            </Group>
          </div>
          {!shownClients.length && <div className="models-empty">
            <p>{t('尚未添加客户端')}</p>
            <div className="models-empty-actions">
              {canImport && <Button type="button" variant="default" onClick={event => openConfiguration(event.currentTarget, 'import')}>{t('导入配置')}</Button>}
              <Button type="button" variant={canImport ? 'outline' : 'default'} className="models-manage-clients" onClick={event => openConfiguration(event.currentTarget, 'clients')}><Plus size={16} aria-hidden="true" />{t('添加客户端')}</Button>
            </div>
          </div>}

          {/* Claude panel */}
          <TabsPanel value={clientRoute === 'claude' ? selectedClient : 'claude'} keepMounted
            {...singleClientPanelProps}
            hidden={clientRoute !== 'claude' || !shownClients.includes(selectedClient)}
            className="config-block"
            id="client-panel-claude"
            data-client-panel="claude"
          >
            <div className="field-row" data-tour="models-proxy">
              <span className="fr-label">{t("模型服务")}</span>
              <div className="fr-value"><ProviderPicker registry={bridge.providers} client="claude" value={claudeProviderId} onChange={id => void handleProviderChange('claude', id)} /></div>
            </div>
            {CLAUDE_ROLES.map(({ key, label }) => (
              <div key={key} className="field-row">
                <span className="fr-label">{label}</span>
                <div className="fr-value">
                  <ModelPicker
                    value={claudeModels?.[key] ?? ''}
                    disabled={!claudeProviderId}
                    placeholder={!claudeProviderId ? t('请先选择模型服务') : undefined}
                    emptyLabel={claudeMissingKey ? t('当前服务尚未填写密钥') : undefined}
                    footerActions={claudeModelFooter}
                    catalog={claudeCatalog}
                    onChange={id => handleClaudeModelChange(key, id)}
                    noteFor={claudeModelNote}
                    onRefresh={claudeProviderId ? handleRefreshClaudeCatalog : undefined}
                    refreshing={refreshingClaudeCatalog}
                    fallbackVendor={providerLabel(selectedClaudeProvider)}
                    dataAttr={{ 'data-claude-model': key }}
                  />
                </div>
              </div>
            ))}
            <ProviderExtras provider={selectedClaudeProvider} active={active && clientRoute === "claude"} />
            {claudeDesktopSync && (
              <ClaudeEnhancements
                sync={claudeDesktopSync}
                onUpdate={handleClaudeDesktopSyncUpdate}
              />
            )}
          </TabsPanel>

          {/* ChatGPT panel */}
          <TabsPanel value={clientRoute === 'codex' ? selectedClient : 'codex'} keepMounted
            {...singleClientPanelProps}
            hidden={clientRoute !== 'codex' || !shownClients.includes(selectedClient)}
            className="config-block"
            id="client-panel-codex"
            data-client-panel="codex"
          >
            <div className="field-row">
              <span className="fr-label">{t("模型服务")}</span>
              <div className="fr-value"><ProviderPicker registry={bridge.providers} client="codex" value={codexProviderId} onChange={id => void handleProviderChange('codex', id)} /></div>
            </div>
            {codexConfig?.officialCodexPathMissing || codexConfig?.configOwnership === 'external' ? <div className="field-row">
              <span className="fr-label" role="status">{codexConfig.officialCodexPathMissing
                ? t('官方订阅地址缺少 /codex，会导致请求返回 404。') : t('检测到外部连接配置')}</span>
              <div className="fr-value"><Button variant="ghost" size="sm" type="button" disabled={busyCodex}
                onClick={() => void handleProviderChange('codex', codexProviderId)}>{codexConfig.officialCodexPathMissing
                  ? t('重新应用当前服务') : t('接管当前服务')}</Button></div>
            </div> : null}
            <div className="field-row">
              <span className="fr-label">{t("默认模型")}</span>
              <div className="fr-value">
                    <ModelPicker
                      value={codexModelValue}
                      disabled={!codexConfig}
                      emptyLabel={codexMissingKey ? t('当前服务尚未填写密钥') : undefined}
                      footerActions={codexModelFooter}
                      catalog={codexChoiceCatalog}
                      onChange={handleCodexModelChange}
                      noteFor={codexModelNote}
                      onRefresh={handleRefreshCodexCatalog}
                      refreshing={refreshingCodexCatalog}
                      fallbackVendor={selectedCodexProvider ? providerLabel(selectedCodexProvider) : codexProviderId === null ? t('ChatGPT 官方登录') : undefined}
                      dataAttr={{ 'data-codex-model': '' }}
                    />
              </div>
            </div>
            {codexProviderId === null && <OfficialChatgptAccount active={active && clientRoute === 'codex'} />}
            {selectedCodexProvider?.subscriptionAccountId?.startsWith('official-chatgpt') && <OfficialChatgptAccount key={selectedCodexProvider.subscriptionAccountId} accountId={selectedCodexProvider.subscriptionAccountId} active={active && clientRoute === 'codex'} />}
            <ProviderExtras provider={selectedCodexProvider} active={active && clientRoute === "codex"} />
            {enhancements ? (
              <CodexEnhancements
                enhancements={enhancements}
                usageOnly={bridge.runtime?.traceUsageOnly ?? bridge.runtime?.traceWarningGB === 0}
                onUpdate={handleEnhancementsUpdate}
                onAfterUpdate={() => {
                  const generation = providerSwitchGeneration.current.codex;
                  void bridge.api.getCodexConfig()
                    .then(config => {
                      if (generation !== providerSwitchGeneration.current.codex) return;
                      const pending = unsavedCodexChoice.current;
                      setCodexConfig(pending?.providerId === codexProviderId ? pending.config : config);
                      bridge.patch({ codexConfig: config });
                    })
                    .catch(() => undefined);
                }}
              />
            ) : (
              <div className="group">
                <div className="group-label"><span className="eyebrow">{t("ChatGPT 应用增强")}</span></div>
                <div className="field-row">
                  <span className="fr-label" role="status">{enhancementsLoadFailed ? t('增强设置暂未加载') : t('正在加载增强设置…')}</span>
                  <div className="fr-value"><Button variant="outline" type="button" onClick={retryEnhancements}>{t("重新加载")}</Button></div>
                </div>
              </div>
            )}
          </TabsPanel>
          {addedClients.filter(id => modelClientRoute(id) === null).map(id => <TabsPanel key={id} value={id} hidden={selectedClient !== id} keepMounted {...singleClientPanelProps} className="config-block model-client-setup" id={`client-panel-${id}`} data-client-panel={id}>
            <GatewayClientModels client={id} active={active && selectedClient === id} />
          </TabsPanel>)}
        </Tabs>
      </div>
    </section>
  );
}
