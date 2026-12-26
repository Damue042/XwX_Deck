import * as React from 'react';
import { useBridge } from '@/bridge/store';
import { clientRestartRequired, traceClientLabel } from '../../../shared/clientDownloads';
import { lifecycleFailure, traceStartedNotice, traceStoppedNotice } from '../../../shared/lifecycleNotice';
import { t, useLanguage } from '@/lib/i18n';
import { TRACE_ACTION_EVENT, type TraceActionDetail, closeToast, clearLifecycleNotice, openBackups, setLifecycleActionsBusy, showLifecycleNotice, showToast } from '@/lib/toast';
import { useConfirm } from '@/components/ui/confirm-dialog';

type TraceActionIntent = { readonly enabled?: boolean; readonly clientId?: string };

function parseTraceAction(detail: unknown): TraceActionIntent | undefined {
  if (typeof detail === 'boolean') return { enabled: detail };
  if (detail && typeof detail === 'object') {
    const raw = detail as { enabled?: unknown; clientId?: unknown };
    const enabled = typeof raw.enabled === 'boolean' ? raw.enabled : undefined;
    const clientId = typeof raw.clientId === 'string' && raw.clientId ? raw.clientId : undefined;
    if (enabled !== undefined || clientId !== undefined) return { enabled, clientId };
  }
  return undefined;
}

function tracePrerequisiteToastId(clientId: string): string {
  if (clientId === 'codex-cli') return 'model-trace-prerequisite';
  if (clientId === 'claude-cli') return 'claude-desktop-needs-trace';
  return `client-trace-prerequisite:${clientId}`;
}

/** Trace recovery actions are shared by Toast, Signal and tray; no fixed banner. */
export function TraceRecoveryActions(): null {
  useLanguage();
  const { api, runtime, patch } = useBridge();
  const runtimeRef = React.useRef(runtime);
  runtimeRef.current = runtime;
  const confirm = useConfirm();
  const busyRef = React.useRef(false);
  const pendingTraceAction = React.useRef<TraceActionIntent | undefined>(undefined);
  const codexTraceActive = runtime?.tracingEnabled === true
    && !runtime.clients?.some(client => client.id === 'codex-cli' && !client.enabled);
  const claudeTraceActive = runtime?.tracingEnabled === true
    && !runtime.clients?.some(client => client.id === 'claude-cli' && !client.enabled);
  const activeGatewayClientsKey = (runtime?.clients ?? [])
    .filter(client => client.id !== 'codex-cli' && client.id !== 'claude-cli' && client.enabled && (runtime?.tracingEnabled === true || client.id === 'vscode'))
    .map(client => client.id)
    .sort()
    .join(',');
  React.useEffect(() => {
    if (!runtime?.tracingEnabled) return;
    closeToast('trace-start-prerequisite');
  }, [runtime?.tracingEnabled]);
  React.useEffect(() => {
    if (!codexTraceActive) return;
    closeToast('model-trace-prerequisite');
  }, [codexTraceActive]);
  React.useEffect(() => {
    if (!claudeTraceActive) return;
    closeToast('claude-desktop-needs-trace');
  }, [claudeTraceActive]);
  React.useEffect(() => {
    if (!activeGatewayClientsKey) return;
    for (const id of activeGatewayClientsKey.split(',')) closeToast(tracePrerequisiteToastId(id));
  }, [activeGatewayClientsKey]);
  React.useEffect(() => {
    const handle = async (event: Event) => {
      const intent = parseTraceAction((event as CustomEvent<TraceActionDetail>).detail);
      // The Trace switch is also reachable from the Signal page and the tray;
      // a transition already reported by runtime means one is in flight.
      if (!intent) return;
      if (busyRef.current || runtimeRef.current?.traceTransition) {
        pendingTraceAction.current = intent;
        return;
      }
      const { enabled, clientId } = intent;
      const currentRuntime = runtimeRef.current;
      const clientRow = clientId ? currentRuntime?.clients?.find(client => client.id === clientId) : undefined;
      let needsClientEnable = Boolean(clientId && clientRow && !clientRow.enabled);
      let needsTraceToggle = enabled !== undefined && (clientId === undefined || enabled !== currentRuntime?.tracingEnabled);
      if (!needsClientEnable && !needsTraceToggle) {
        if (clientId) closeToast(tracePrerequisiteToastId(clientId));
        return;
      }
      busyRef.current = true;
      setLifecycleActionsBusy(true);
      const restoredClients = enabled === false
        ? (currentRuntime?.clients ?? []).filter(client => client.enabled && client.status === 'taken')
        : [];
      if (needsTraceToggle && currentRuntime) {
        patch({ runtime: { ...currentRuntime, traceTransition: enabled ? 'starting' : 'stopping' } });
      }
      if (needsTraceToggle && enabled === false) showToast('正在恢复直连…', 'info', 'trace-recovery-progress');
      try {
        if (needsClientEnable && clientId && typeof api.getState === 'function') {
          const fresh = await api.getState().catch(() => null);
          if (fresh) {
            runtimeRef.current = fresh;
            const freshRow = fresh.clients?.find(client => client.id === clientId);
            needsClientEnable = Boolean(freshRow && !freshRow.enabled);
            if (enabled !== undefined && fresh.tracingEnabled === enabled) needsTraceToggle = false;
            if (!needsClientEnable) {
              patch({ runtime: needsTraceToggle ? { ...fresh, traceTransition: enabled ? 'starting' : 'stopping' } : fresh });
              if (!needsTraceToggle) {
                closeToast(tracePrerequisiteToastId(clientId));
                return;
              }
            }
          }
        }
        if (needsClientEnable && clientId) {
          const toggle = clientId === 'claude-cli' || clientId === 'codex-cli'
            ? api.toggleClient(clientId)
            : api.toggleGatewayClient?.(clientId);
          if (toggle) {
            const clientNext = await toggle;
            runtimeRef.current = clientNext;
            closeToast(`client-route-disabled:${clientId}`);
            if (needsTraceToggle) {
              patch({ runtime: { ...clientNext, traceTransition: enabled ? 'starting' : 'stopping' } });
            } else {
              if (!patch({ runtime: clientNext })) return;
              closeToast(tracePrerequisiteToastId(clientId));
              if (clientNext.lastError) {
                showLifecycleNotice(lifecycleFailure(clientNext.lastError, t('接入 Trace')));
              } else if (!clientNext.clients.some(client => client.id === clientId && client.enabled && client.status === 'skipped')) {
                const label = traceClientLabel(clientId, clientNext.clients.find(client => client.id === clientId)?.label || clientId);
                showToast(t('已在 Trace 中开启 {0}', label), 'success');
              }
              return;
            }
          }
        }
        if (needsTraceToggle && enabled !== undefined) {
          const next = { ...await api.toggleTracing(enabled, !enabled), traceTransition: undefined };
          runtimeRef.current = next;
          if (!patch({ runtime: next })) return;
          if (next.lastError) {
            showLifecycleNotice(lifecycleFailure(next.lastError, '更新 Trace'));
          } else if (next.tracingEnabled && next.clients.some(client => client.enabled && client.status === 'skipped')) {
            // App publishes skipped-client guidance through the shared Toast queue.
          } else if (next.tracingEnabled) {
            // The model page resumes a selection that was waiting for Trace, so this
            // must not ask for a re-selection the user may not owe.
            showLifecycleNotice(traceStartedNotice(next.claudeDesktopRestart, next.codexModelCatalogManaged));
          } else {
            const restoredMessage = restoredClients.length === 1
              ? t(clientRestartRequired(restoredClients[0].id)
                ? '{0} 已恢复原配置，重新打开后生效'
                : '{0} 已恢复原配置', traceClientLabel(restoredClients[0].id, restoredClients[0].label || restoredClients[0].id))
              : restoredClients.length > 1
                ? t(restoredClients.some(client => clientRestartRequired(client.id))
                  ? '客户端已恢复原配置，需要重启的客户端请重新打开'
                  : '客户端已恢复原配置')
                : undefined;
            showLifecycleNotice(traceStoppedNotice(next.backgroundGatewayAction === 'close', next.claudeDesktopRestart, next.connectionNotice, next.codexModelCatalogManaged, restoredMessage));
          }
        }
      } catch (error) {
        let failure = error;
        try {
          const state = await api.getState();
          runtimeRef.current = state;
          patch({ runtime: { ...state, traceTransition: undefined } });
          if (state.lastError) failure = state.lastError;
        } catch { /* Keep the original failure if the state read also fails. */ }
        showLifecycleNotice(lifecycleFailure(failure, needsTraceToggle ? (enabled ? '开启 Trace' : '关闭 Trace') : t('接入 Trace')));
      } finally {
        closeToast('trace-recovery-progress');
        busyRef.current = false;
        setLifecycleActionsBusy(false);
        const pending = pendingTraceAction.current;
        pendingTraceAction.current = undefined;
        if (pending !== undefined) {
          const detail: TraceActionDetail = pending.clientId ? pending : Boolean(pending.enabled);
          void handle(new CustomEvent<TraceActionDetail>(TRACE_ACTION_EVENT, { detail }));
        }
      }
    };
    window.addEventListener(TRACE_ACTION_EVENT, handle);
    return () => window.removeEventListener(TRACE_ACTION_EVENT, handle);
  }, [api, patch, confirm]);
  React.useEffect(() => {
    if (runtime?.traceTransition || busyRef.current || pendingTraceAction.current === undefined) return;
    const pending = pendingTraceAction.current;
    pendingTraceAction.current = undefined;
    const detail: TraceActionDetail = pending.clientId ? pending : Boolean(pending.enabled);
    window.dispatchEvent(new CustomEvent<TraceActionDetail>(TRACE_ACTION_EVENT, { detail }));
  }, [runtime?.traceTransition]);
  React.useEffect(() => {
    const handle = async () => {
      if (busyRef.current) return;
      if (!await confirm({
        title: '修复 XwX Deck 设置？',
        body: '会先备份原设置文件，再恢复能安全读取的内容；无法读取的设置将使用最小可用默认值。修复后可继续配置模型服务。',
        confirmText: '备份并修复'
      })) return;
      busyRef.current = true;
      setLifecycleActionsBusy(true);
      showToast('正在修复设置…', 'info');
      try {
        const repaired = await api.repairUnreadableSettings();
        const backupAction = { children: '查看备份', onClick: () => openBackups(repaired.backupPath) };
        clearLifecycleNotice();
        const next = await api.getState();
        patch({ runtime: next });
        const refreshes = await Promise.allSettled([
          api.getProviders(), api.getCodexConfig()
        ]);
        if (refreshes[0].status === 'fulfilled') patch({ providers: refreshes[0].value });
        if (refreshes[1].status === 'fulfilled') patch({ codexConfig: refreshes[1].value });
        if (next.lastError) {
          showToast(t('设置已修复，部分连接仍需处理'), 'warning', undefined, {
            diagnostic: true,
            actionProps: backupAction,
            description: lifecycleFailure(next.lastError, t('恢复运行状态')).description
          });
        } else if (repaired.lostProviderSettings) {
          showToast(t('设置文件已重建'), 'warning', undefined, {
            actionProps: backupAction,
            description: t('原文件已备份。服务连接、ChatGPT 和 Claude 的模型选择需要重新设置。')
          });
        } else {
          showToast(t('设置已修复'), 'success', undefined, { actionProps: backupAction });
        }
      } catch (error) {
        showToast(t('设置修复失败'), 'error', undefined, {
          description: error instanceof Error ? error.message : String(error),
          actionProps: {
            type: 'button',
            children: t('修复'),
            onClick: () => window.dispatchEvent(new Event('xwxdeck:repair-settings'))
          }
        });
      } finally {
        busyRef.current = false;
        setLifecycleActionsBusy(false);
      }
    };
    window.addEventListener('xwxdeck:repair-settings', handle);
    return () => window.removeEventListener('xwxdeck:repair-settings', handle);
  }, [api, patch, confirm]);
  const skippedClient = runtime?.tracingEnabled
    ? runtime.clients.find(client => client.enabled && client.status === 'skipped') : undefined;
  const skippedSignature = skippedClient ? `${skippedClient.id}:${skippedClient.detail}` : '';
  const lastSkipped = React.useRef('');
  React.useEffect(() => {
    if (lastSkipped.current === skippedSignature) return;
    lastSkipped.current = skippedSignature;
    if (!skippedClient) { closeToast('trace-skipped-client'); return; }
    showToast(t('{0} 未接入 Trace', traceClientLabel(skippedClient.id, skippedClient.label || skippedClient.id)), 'info', 'trace-skipped-client', {
      description: skippedClient.detail || t('客户端尚未接入，请检查客户端配置。')
    });
  }, [skippedSignature]);
  return null;
}
