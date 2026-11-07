import * as React from 'react';
import { useBridge } from '@/bridge/store';
import { lifecycleFailure, traceStartedNotice, traceStoppedNotice } from '../../../shared/lifecycleNotice';
import { TRACE_ACTION_EVENT, closeToast, clearLifecycleNotice, openBackups, setLifecycleActionsBusy, showLifecycleNotice, showToast } from '@/lib/toast';
import { useConfirm } from '@/components/ui/confirm-dialog';

/** Trace recovery actions are shared by Toast, Signal and tray; no fixed banner. */
export function TraceRecoveryActions(): null {
  const { api, runtime, patch } = useBridge();
  const runtimeRef = React.useRef(runtime);
  runtimeRef.current = runtime;
  const confirm = useConfirm();
  const busyRef = React.useRef(false);
  const pendingTraceAction = React.useRef<boolean | undefined>(undefined);
  React.useEffect(() => {
    if (!runtime?.tracingEnabled) return;
    closeToast('model-trace-prerequisite');
    closeToast('claude-desktop-needs-trace');
    closeToast('trace-start-prerequisite');
  }, [runtime?.tracingEnabled]);
  React.useEffect(() => {
    const handle = async (event: Event) => {
      const enabled = (event as CustomEvent<boolean>).detail;
      // The Trace switch is also reachable from the Signal page and the tray;
      // a transition already reported by runtime means one is in flight.
      if (typeof enabled !== 'boolean') return;
      if (busyRef.current || runtime?.traceTransition) {
        pendingTraceAction.current = enabled;
        return;
      }
      busyRef.current = true;
      setLifecycleActionsBusy(true);
      const currentRuntime = runtimeRef.current;
      if (currentRuntime) patch({ runtime: { ...currentRuntime, traceTransition: enabled ? 'starting' : 'stopping' } });
      if (!enabled) showToast('正在恢复直连…', 'info', 'trace-recovery-progress');
      try {
        const next = { ...await api.toggleTracing(enabled, !enabled), traceTransition: undefined };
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
          showLifecycleNotice(traceStoppedNotice(next.backgroundGatewayAction === 'close', next.claudeDesktopRestart, next.connectionNotice, next.codexModelCatalogManaged));
        }
      } catch (error) {
        let failure = error;
        try {
          const state = await api.getState();
          patch({ runtime: { ...state, traceTransition: undefined } });
          if (state.lastError) failure = state.lastError;
        } catch { /* Keep the original failure if the state read also fails. */ }
        showLifecycleNotice(lifecycleFailure(failure, enabled ? '开启 Trace' : '关闭 Trace'));
      } finally {
        closeToast('trace-recovery-progress');
        busyRef.current = false;
        setLifecycleActionsBusy(false);
        const pending = pendingTraceAction.current;
        pendingTraceAction.current = undefined;
        if (pending !== undefined) {
          void handle(new CustomEvent<boolean>(TRACE_ACTION_EVENT, { detail: pending }));
        }
      }
    };
    window.addEventListener(TRACE_ACTION_EVENT, handle);
    return () => window.removeEventListener(TRACE_ACTION_EVENT, handle);
  }, [api, patch, runtime, confirm]);
  React.useEffect(() => {
    if (runtime?.traceTransition || busyRef.current || pendingTraceAction.current === undefined) return;
    const enabled = pendingTraceAction.current;
    pendingTraceAction.current = undefined;
    window.dispatchEvent(new CustomEvent<boolean>(TRACE_ACTION_EVENT, { detail: enabled }));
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
          api.getProviders(), api.getModelServices(), api.getCodexConfig()
        ]);
        if (refreshes[0].status === 'fulfilled') patch({ providers: refreshes[0].value });
        if (refreshes[1].status === 'fulfilled') patch({ modelServices: refreshes[1].value });
        if (refreshes[2].status === 'fulfilled') patch({ codexConfig: refreshes[2].value });
        if (next.lastError) {
          showToast('设置已修复，部分连接仍需处理', 'warning', undefined, {
            diagnostic: true,
            actionProps: backupAction,
            description: lifecycleFailure(next.lastError, '恢复运行状态').description
          });
        } else if (repaired.lostProviderSettings) {
          showToast('设置文件已重建', 'warning', undefined, {
            actionProps: backupAction,
            description: '原文件已备份。服务连接、ChatGPT 和 Claude 的模型选择需要重新设置。'
          });
        } else {
          showToast('设置已修复', 'success', undefined, { actionProps: backupAction });
        }
      } catch (error) {
        showToast('设置修复失败', 'error', undefined, {
          description: error instanceof Error ? error.message : String(error),
          actionProps: {
            type: 'button',
            children: '修复',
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
    showToast(`${skippedClient.id === 'codex-cli' ? 'ChatGPT' : 'Claude'} 未接入 Trace`, 'info', 'trace-skipped-client', {
      description: skippedClient.detail || '客户端尚未接入，请检查客户端配置。'
    });
  }, [skippedSignature]);
  return null;
}
