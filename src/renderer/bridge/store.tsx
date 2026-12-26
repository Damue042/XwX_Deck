import { initialBridgeState, loadEditionState, type EditionBridgeState } from '@/edition/bridge';
import type { ProviderSnapshot } from '../../shared/providers';
import * as React from 'react';
import { getApi, isDesktop } from './api';
import { showLifecycleNotice, recordDiagnosticNotice } from '@/lib/toast';
import { lifecycleFailure } from '../../shared/lifecycleNotice';
import type {
  ClaudeModelSettings,
  ClaudeDesktopSyncSnapshot,
  CodexConfigSnapshot,
  CodexEnhancementsSnapshot,
  ManagerTraceStats,
  ModelCatalogEntry,
  XwXDeckRuntimeState,
  XwXDeckUpdateState,
  CompatibleServiceConfigSnapshot,
} from './types';

export interface BridgeState extends EditionBridgeState {
  readonly modelClients: readonly import('../../shared/clientDownloads').DownloadClientId[];
  readonly compatibleServiceConfig: CompatibleServiceConfigSnapshot | null;
  readonly providers: ProviderSnapshot | null;
  readonly api: ReturnType<typeof getApi>;
  readonly runtime: XwXDeckRuntimeState | null;
  readonly traceStats: ManagerTraceStats | null;
  readonly updateState: XwXDeckUpdateState | null;
  readonly claudeModels: ClaudeModelSettings | null;
  readonly claudeDesktopSync: ClaudeDesktopSyncSnapshot | null;
  readonly codexConfig: CodexConfigSnapshot | null;
  readonly codexEnhancements: CodexEnhancementsSnapshot | null;
  readonly modelCatalog: readonly ModelCatalogEntry[];
  readonly loadIssues: readonly string[];
  readonly booted: boolean;
  /** Publish committed API results so every page observes one coherent snapshot. */
  readonly patch: (partial: BridgePatch) => boolean;
  /** Fetch fresh trace stats and push them into the store. */
  readonly refreshStats: () => Promise<void>;
  readonly retryInitialData: () => void;
}

type BridgeData = Omit<BridgeState, 'api' | 'patch' | 'refreshStats' | 'retryInitialData'>;
export type BridgePatch = Partial<Omit<BridgeData, 'booted' | 'loadIssues'>>;

const BridgeContext = React.createContext<BridgeState | null>(null);

export function useBridge(): BridgeState {
  const ctx = React.useContext(BridgeContext);
  if (!ctx) throw new Error('useBridge must be used inside BridgeProvider');
  return ctx;
}

interface Props {
  readonly children: React.ReactNode;
}

const BOOT_REQUEST_TIMEOUT_MS = 8_000;

export function BridgeProvider({ children }: Props): React.ReactElement {
  const api = React.useMemo(() => getApi(), []);
  const [state, setState] = React.useState<BridgeData>({
    ...initialBridgeState,
    modelClients: [],
    compatibleServiceConfig: null,
    providers: null,
    runtime: null,
    traceStats: null,
    updateState: null,
    claudeModels: null,
    claudeDesktopSync: null,
    codexConfig: null,
    codexEnhancements: null,
    modelCatalog: [],
    loadIssues: [],
    booted: false,
  });
  const stateRef = React.useRef(state);
  const stateIssuesRef = React.useRef<readonly string[]>([]);
  stateIssuesRef.current = state.loadIssues;
  const retryInitialDataRef = React.useRef<() => void>(() => undefined);
  const retryInitialData = React.useCallback(() => retryInitialDataRef.current(), []);
  const mountedRef = React.useRef(true);
  React.useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);
  const revisionRef = React.useRef(0);
  const fieldRevisionsRef = React.useRef(new Map<string, number>());
  const commit = React.useCallback((partial: Partial<BridgeData>, startedAt?: number) => {
    if (!mountedRef.current) return false;
    const rawIncoming = partial.runtime;
    const current = stateRef.current.runtime;
    // Carry over cached custom background URL when capture broadcasts omit the
    // multi-MB Base64 string because customImageFile is unchanged.
    const incoming = rawIncoming && rawIncoming.traceAppearance?.customImageUnchanged
      && current?.traceAppearance?.customImageUrl
      && current.traceAppearance.customImageFile === rawIncoming.traceAppearance.customImageFile
      ? {
          ...rawIncoming,
          traceAppearance: {
            ...rawIncoming.traceAppearance,
            customImageUrl: current.traceAppearance.customImageUrl,
          },
        }
      : rawIncoming;
    const normalizedPartial = incoming !== rawIncoming ? { ...partial, runtime: incoming } : partial;
    const staleRuntime = !!(incoming && current && (incoming.revision ?? 0) < (current.revision ?? 0));
    const accepted = Object.fromEntries(Object.entries(normalizedPartial).filter(([key, value]) => (
      (startedAt === undefined || (fieldRevisionsRef.current.get(key) ?? 0) <= startedAt)
      && (key !== 'runtime' || !staleRuntime)
      && (key !== 'traceStats' || JSON.stringify(value) !== JSON.stringify(stateRef.current.traceStats))
    ))) as Partial<BridgeData>;
    // A newer push of the same completed action may precede its IPC result.
    // Preserve that notice, but suppress results of an obsolete action.
    const noticeCurrent = !incoming || !!accepted.runtime || !!(current
      && incoming.tracingEnabled === current.tracingEnabled
      && incoming.traceTransition === current.traceTransition
      && incoming.lastError === current.lastError
      && JSON.stringify(incoming.connectionNotice) === JSON.stringify(current.connectionNotice));
    const keys = Object.keys(accepted);
    if (!keys.length) return noticeCurrent;
    // Reads keep their start order, so an earlier read finishing first cannot
    // suppress a later one. Explicit patches/push events advance that order.
    const revision = startedAt ?? ++revisionRef.current;
    for (const key of keys) fieldRevisionsRef.current.set(key, revision);
    stateRef.current = { ...stateRef.current, ...accepted };
    setState(previous => ({ ...previous, ...accepted }));
    return noticeCurrent;
  }, []);

  const patch = React.useCallback((partial: BridgePatch) => {
    return commit(partial);
  }, [commit]);

  React.useEffect(() => {
    let alive = true;
    let lastStatsKey = '';
    const update = (partial: Partial<BridgeData>, startedAt?: number) => {
      if (alive) commit(partial, startedAt);
    };

    // A slow client IPC must not hold back data already available from the
    // other clients. Each result updates its own slice as soon as it arrives.
    const jobs = new Map<string, () => void>();
    const generations = new Map<string, number>();
    const timers = new Set<ReturnType<typeof setTimeout>>();
    const setIssue = (label: string, issue: string | null) => {
      if (!alive) return;
      const prefix = `${label}：`;
      setState(previous => {
        const nextEntry = issue ? `${prefix}${issue}` : null;
        const hadPrefix = previous.loadIssues.some(item => item.startsWith(prefix));
        if (!nextEntry && !hadPrefix) return previous;
        if (nextEntry && previous.loadIssues.length === 1 && previous.loadIssues[0] === nextEntry) return previous;
        const filtered = previous.loadIssues.filter(item => !item.startsWith(prefix));
        const nextIssues = nextEntry ? [...filtered, nextEntry] : filtered;
        if (nextIssues.length === previous.loadIssues.length && nextIssues.every((item, i) => item === previous.loadIssues[i])) {
          return previous;
        }
        return { ...previous, loadIssues: nextIssues };
      });
    };
    const load = <T,>(request: () => Promise<T>, label: string, project: (value: T) => Partial<BridgeData>) => {
      let pending = false;
      let queued = false;
      const run = () => {
        if (!alive) return;
        if (pending) { queued = true; return; }
        pending = true;
        queued = false;
        const startedAt = ++revisionRef.current;
        const generation = (generations.get(label) ?? 0) + 1;
        generations.set(label, generation);
        setIssue(label, null);
        const timer = setTimeout(() => {
          if (generations.get(label) === generation) setIssue(label, '仍在加载，可继续使用其他功能或重试');
        }, BOOT_REQUEST_TIMEOUT_MS);
        timers.add(timer);
        void request().then(value => {
          if (alive && generations.get(label) === generation) {
            update(project(value), startedAt);
            setIssue(label, null);
          }
        }).catch(error => {
          if (!alive || generations.get(label) !== generation) return;
          setIssue(label, '加载失败，可重试');
          if (label === '加载应用状态') showLifecycleNotice(lifecycleFailure(error, label));
          else recordDiagnosticNotice(lifecycleFailure(error, label));
        }).finally(() => {
          clearTimeout(timer);
          timers.delete(timer);
          pending = false;
          if (queued) run();
        });
      };
      jobs.set(label, run);
      run();
    };
    retryInitialDataRef.current = () => {
      for (const issue of stateIssuesRef.current) jobs.get(issue.split('：', 1)[0])?.();
    };
    update({ booted: true });
    load(() => api.getState(), '加载应用状态', runtime => ({ runtime }));
    load(() => api.getTraceStats(), '加载 Trace 统计', traceStats => ({ traceStats }));
    load(() => api.getUpdateState(), '加载更新状态', updateState => ({ updateState }));
    load(() => api.getClaudeModels(), '加载 Claude 模型', claudeModels => ({ claudeModels }));
    load(() => api.getClaudeDesktopSync(), '加载 Claude Desktop 设置', claudeDesktopSync => ({ claudeDesktopSync }));
    load(() => api.getCodexConfig(), '加载 ChatGPT 配置', codexConfig => ({ codexConfig }));
    load(() => api.getCodexEnhancements(), '加载 ChatGPT 增强设置', codexEnhancements => ({ codexEnhancements }));
    load(() => api.getCompatibleServiceConfig(), '加载模型服务配置', compatibleServiceConfig => ({ compatibleServiceConfig }));
    if (api.getModelClients) load(() => api.getModelClients!(), "加载客户端", modelClients => ({ modelClients }));
    load(() => api.getProviders(), '加载模型服务列表', providers => ({ providers }));
    loadEditionState(api, load);

    // Subscriptions
    const unsubState = api.onState(async (incoming) => {
      update({ runtime: incoming });
      // Theme, updater and configuration notices do not change Trace totals.
      // Avoid a full statistics IPC for every unrelated state notification.
      const statsKey = `${incoming.traceRoot}:${incoming.sessions}:${incoming.traces}:${incoming.tracingEnabled}:${incoming.traceHistoryRevision ?? 0}`;
      if (statsKey === lastStatsKey) return;
      lastStatsKey = statsKey;
      const startedAt = ++revisionRef.current;
      const stats = await api.getTraceStats().catch(() => null);
      if (stats && statsKey === lastStatsKey) update({ traceStats: stats }, startedAt);
    });
    const unsubUpdate = api.onUpdateState((incoming) => {
      update({ updateState: incoming });
    });

    const unsubShowUpdate = api.onShowUpdateDetails(() => {
      // Handled via custom event so the shell can react without prop drilling.
      window.dispatchEvent(new CustomEvent('xwxdeck:show-update-details'));
    });

    const metadataChanged = () => {
      for (const label of ['加载 Claude 模型', '加载 ChatGPT 配置', '加载模型服务配置', '加载模型服务列表']) jobs.get(label)?.();
    };
    window.addEventListener('xwxdeck:metadata-changed', metadataChanged);

    // Mark runtime on body for smoke tests.
    document.body.dataset.runtime = isDesktop() ? 'desktop' : 'preview';

    return () => {
      alive = false;
      for (const timer of timers) clearTimeout(timer);
      timers.clear();
      retryInitialDataRef.current = () => undefined;
      unsubState();
      unsubUpdate();
      unsubShowUpdate();
      window.removeEventListener('xwxdeck:metadata-changed', metadataChanged);
    };
  }, [api, commit]);

  const refreshStats = React.useCallback(async () => {
    const startedAt = ++revisionRef.current;
    try {
      const stats = await api.getTraceStats();
      commit({ traceStats: stats }, startedAt);
    } catch { /* silent */ }
  }, [api, commit]);

  // Trace stop can restore a different direct provider; keep the model page
  // consistent with the configuration that actually committed.
  const tracingEnabled = state.runtime?.tracingEnabled;
  const previousTracing = React.useRef<boolean | undefined>(undefined);
  React.useEffect(() => {
    if (tracingEnabled === undefined) return;
    const previous = previousTracing.current;
    previousTracing.current = tracingEnabled;
    // Initial reads already load these fields. Refresh only a real transition.
    if (previous === undefined || previous === tracingEnabled) return;
    let alive = true;
    const startedAt = ++revisionRef.current;
    void api.getCodexConfig().then(codexConfig => { if (alive) commit({ codexConfig }, startedAt); }).catch(() => undefined);
    void api.getProviders().then(providers => { if (alive) commit({ providers }, startedAt); }).catch(() => undefined);
    return () => { alive = false; };
  }, [api, commit, tracingEnabled]);

  const value = React.useMemo(
    (): BridgeState => ({ api, ...state, patch, refreshStats, retryInitialData }),
    [api, state, patch, refreshStats, retryInitialData],
  );

  return <BridgeContext.Provider value={value}>{children}</BridgeContext.Provider>;
}
