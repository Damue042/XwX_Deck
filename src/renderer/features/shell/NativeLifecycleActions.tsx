import * as React from 'react';
import { useBridge } from '@/bridge/store';
import { useConfirm } from '@/components/ui/confirm-dialog';
import { showToast } from '@/lib/toast';
import { t } from '@/lib/i18n';
import { userErrorMessage } from '@/lib/errors';

export function NativeLifecycleActions(): null {
  const { api, booted, runtime, loadIssues } = useBridge();
  const confirm = useConfirm();
  const exitPending = React.useRef(false);
  const resetSeen = React.useRef(false);
  const startupConfirmed = React.useRef(false);
  const startupPending = React.useRef(false);
  React.useEffect(() => {
    if (!booted || !runtime || (loadIssues ?? []).length > 0 || startupConfirmed.current || startupPending.current || !api.confirmUpdateStartup) return;
    // A mounted shell plus a successful backend snapshot is stronger than an
    // HTML load event. Do not acknowledge a blank or failed initial renderer.
    // Effects run after the React commit. Do not require a painted animation
    // frame: a legitimate unattended update may start while the Mac is locked.
    let cancelled = false;
    void Promise.resolve().then(() => {
      if (cancelled) return;
      startupPending.current = true;
      void api.confirmUpdateStartup?.().then(() => { startupConfirmed.current = true; }).catch(error => {
        if (!cancelled) showToast(t('无法确认更新启动'), 'error', 'update-startup-confirmation', { description: userErrorMessage(error) });
      }).finally(() => { startupPending.current = false; });
    });
    return () => { cancelled = true; };
  }, [api, booted, runtime, loadIssues]);
  React.useEffect(() => {
    const clipboardError = (event: Event) => showToast((event as CustomEvent<string>).detail, 'error', 'clipboard-error');
    const validationError = (event: Event) => {
      if (document.documentElement.dataset.platform !== 'win32') return;
      const field = event.target;
      if (!(field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement || field instanceof HTMLSelectElement)) return;
      event.preventDefault();
      // Keep constraint validation; replace only the WebView's default bubble.
      if (field.form?.querySelector('input:invalid,textarea:invalid,select:invalid') !== field) return;
      field.focus({ preventScroll: true });
      showToast(field.validationMessage, 'error', 'form-validation');
    };
    const exit = async () => {
      if (exitPending.current) return;
      exitPending.current = true;
      try {
        await api.confirmApplicationExit();
      } catch (error) {
        showToast(t('退出请求未完成，请重试'), 'error', 'application-exit', { description: userErrorMessage(error) });
      } finally { exitPending.current = false; }
    };
    window.addEventListener('xwxdeck:request-exit', exit);
    window.addEventListener('xwxdeck:clipboard-error', clipboardError);
    document.addEventListener('invalid', validationError, true);
    return () => {
      window.removeEventListener('xwxdeck:request-exit', exit);
      window.removeEventListener('xwxdeck:clipboard-error', clipboardError);
      document.removeEventListener('invalid', validationError, true);
    };
  }, [api]);
  React.useEffect(() => {
    if (!booted || resetSeen.current || !api.getApplicationResetResult) return;
    let cancelled = false;
    void api.getApplicationResetResult().then(async result => {
      if (cancelled || !result || result.noticeSeen || resetSeen.current) return;
      resetSeen.current = true;
      const failed = result.status !== 'completed';
      const skipped = result.skippedClientFiles?.length ?? 0;
      const detail = failed ? t('重置未完成：{0}', result.reason ?? t('请检查恢复记录')) : skipped ? t('应用重置完成；{0} 个客户端文件因外部变化或占用而保留，请核对后再处理。', skipped) : t('应用已重置，原数据与凭据恢复记录已归档。客户端历史、Skills 与 Agents 保留。');
      const open = await confirm({ title: t(failed ? '重置未完成' : '重置完成'), body: <>{detail}{result.backupPath && <span className="mt-2 block break-all">{t('备份：')}{result.backupPath}</span>}</>, confirmText: t('打开备份'), cancelText: t('继续') });
      await api.acknowledgeApplicationResetResult(result.atMs, open);
    }).catch(error => { if (!cancelled) showToast(t('无法读取重置记录'), 'error', 'reset-result', { description: userErrorMessage(error) }); });
    return () => { cancelled = true; };
  }, [api, booted, confirm]);
  return null;
}
