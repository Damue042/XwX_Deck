import { Button } from '@/components/ui/button';
import { Toggle } from '@/features/shell/Toggle';
import { useConfirm } from '@/components/ui/confirm-dialog';
import { HelpLabel } from '@/components/ui/help-label';
import { t, useLanguage } from '@/lib/i18n';
import { SidePanel, SidePanelTrigger } from '@/components/ui/side-panel';
import * as React from 'react';
import { ArrowLeft, ChevronRight, X } from 'lucide-react';
import { useBridge } from '@/bridge/store';
import {
  DIAGNOSTIC_NOTICE_EVENT,
  OPEN_FEEDBACK_EVENT,
  OPEN_REPAIR_EVENT,
  RESTORE_CLIENT_CONFIG_EVENT,
  clearLastDiagnosticNotice,
  noticeActionLabel,
  readLastDiagnosticNotice,
  readRecentDiagnosticNotices,
  runNoticeAction,
  showErrorToast,
  showToast,
  type DiagnosticFeedbackContext,
} from '@/lib/toast';
import type { DiagnosticReportItem } from '@/bridge/types';
import { TraceIndexRepairSection } from './TraceIndexRepairSection';
import { lifecycleFailure, type LifecycleNotice } from '../../../shared/lifecycleNotice';

function subscribeDiagnosticNotices(listener: () => void): () => void {
  window.addEventListener(DIAGNOSTIC_NOTICE_EVENT, listener);
  return () => window.removeEventListener(DIAGNOSTIC_NOTICE_EVENT, listener);
}

const REPORTER_KEY = 'xwxdeck.feedbackReporter';

interface Props {
  readonly onOpenReset: () => void;
}

export function RepairCenterSheet({
  onOpenReset,
}: Props): React.ReactElement {
  const language = useLanguage();
  const bridge = useBridge();
  const confirm = useConfirm();
  const [open, setOpen] = React.useState(false);
  const [restoringClient, setRestoringClient] = React.useState<'claude' | 'codex' | null>(null);
  const restoreFallbackTimerRef = React.useRef<number | null>(null);
  const [feedbackOpen, setFeedbackOpen] = React.useState(false);
  const [feedbackContext, setFeedbackContext] = React.useState<DiagnosticFeedbackContext | undefined>(undefined);
  const [note, setNote] = React.useState('');
  const [includeCodex, setIncludeCodex] = React.useState(false);
  const [reporter, setReporter] = React.useState(() => {
    try { return window.localStorage.getItem(REPORTER_KEY) ?? ''; } catch { return ''; }
  });
  const [preview, setPreview] = React.useState<Record<string, unknown> | null>(null);
  const [submitting, setSubmitting] = React.useState(false);
  const [exporting, setExporting] = React.useState(false);
  const [submitted, setSubmitted] = React.useState<{ reportId: string; feishuNotified: boolean } | null>(null);
  const [submitError, setSubmitError] = React.useState('');
  const [doctorBusy, setDoctorBusy] = React.useState(false);
  const [doctorReport, setDoctorReport] = React.useState<{
    readonly checkedAt: string;
    readonly overall: 'ok' | 'warn' | 'error';
    readonly checks: ReadonlyArray<{
      readonly id: string;
      readonly label: string;
      readonly status: 'ok' | 'warn' | 'error';
      readonly detail: string;
    }>;
  } | null>(null);
  const [doctorError, setDoctorError] = React.useState('');
  const [myReports, setMyReports] = React.useState<readonly DiagnosticReportItem[]>([]);
  const [confirmingReportId, setConfirmingReportId] = React.useState<string | null>(null);
  const recentNotice = React.useSyncExternalStore(subscribeDiagnosticNotices, readLastDiagnosticNotice);
  const currentNotice = bridge.runtime?.lastError
    ? lifecycleFailure(bridge.runtime.lastError, t('恢复运行状态'))
    : bridge.runtime?.connectionNotice ?? bridge.runtime?.lifecycleNotice;
  const notices = [currentNotice, recentNotice]
    .filter((notice, index, values) => notice && values.findIndex(item =>
      item?.message === notice.message && item?.description === notice.description) === index);

  const openFeedback = React.useCallback((context?: DiagnosticFeedbackContext) => {
    setIncludeCodex(false);
    setFeedbackContext(context);
    setSubmitted(null);
    setSubmitError('');
    setFeedbackOpen(true);
    setOpen(true);
  }, []);

  React.useEffect(() => {
    const show = () => { setFeedbackOpen(false); setOpen(true); };
    const showFeedback = (event: Event) => {
      openFeedback((event as CustomEvent<DiagnosticFeedbackContext | undefined>).detail);
    };
    window.addEventListener(OPEN_REPAIR_EVENT, show);
    window.addEventListener(OPEN_FEEDBACK_EVENT, showFeedback);
    return () => {
      window.removeEventListener(OPEN_REPAIR_EVENT, show);
      window.removeEventListener(OPEN_FEEDBACK_EVENT, showFeedback);
    };
  }, [openFeedback]);

  React.useEffect(() => {
    if (!open || !feedbackOpen || !bridge.api?.getDiagnosticPreview) return;
    let cancelled = false;
    void bridge.api.getDiagnosticPreview(feedbackContext ? { ...feedbackContext } : {})
      .then(data => { if (!cancelled) setPreview(data); })
      .catch(() => { if (!cancelled) setPreview(null); });
    return () => { cancelled = true; };
  }, [open, feedbackOpen, feedbackContext, bridge.api]);

  const loadMyReports = React.useCallback(async () => {
    if (!bridge.api?.listMyDiagnosticReports) return;
    try {
      const result = await bridge.api.listMyDiagnosticReports({ limit: 8 });
      setMyReports(Array.isArray(result?.reports) ? result.reports : []);
    } catch {
      /* keep silent when offline */
    }
  }, [bridge.api]);

  React.useEffect(() => {
    if (!open || feedbackOpen) return;
    void loadMyReports();
  }, [open, feedbackOpen, loadMyReports]);

  const handleConfirmReport = React.useCallback(async (reportId: string, action: 'resolve' | 'reopen') => {
    if (confirmingReportId || !bridge.api?.confirmDiagnosticReport) return;
    setConfirmingReportId(reportId);
    try {
      const result = await bridge.api.confirmDiagnosticReport({ reportId, action });
      if (result?.report) {
        setMyReports(prev => prev.map(item => (item.reportId === reportId ? result.report : item)));
      } else {
        void loadMyReports();
      }
      showToast(action === 'resolve' ? t('已标记问题已解决') : t('已重新打开工单'), 'success');
    } catch (failure) {
      showErrorToast(t('更新工单状态失败'), failure);
    } finally {
      setConfirmingReportId(null);
    }
  }, [confirmingReportId, bridge.api, loadMyReports]);

  React.useEffect(() => () => {
    if (restoreFallbackTimerRef.current !== null) {
      window.clearTimeout(restoreFallbackTimerRef.current);
      restoreFallbackTimerRef.current = null;
    }
  }, []);

  const managedClients = (['claude', 'codex'] as const)
    .map(client => {
      const id = bridge.providers?.active[client];
      const provider = id ? bridge.providers?.connections.find(item => item.id === id) : undefined;
      return provider ? { client, provider } : null;
    })
    .filter((item): item is {
      client: 'claude' | 'codex';
      provider: NonNullable<typeof bridge.providers>['connections'][number];
    } => item !== null);

  const handleRestoreClient = React.useCallback(async (
    client: 'claude' | 'codex',
    clientLabel: string,
    providerName: string,
  ) => {
    if (restoringClient !== null) return;
    const confirmed = await confirm({
      title: t('将 {0} 切回官方连接？', clientLabel),
      body: t(
        '将移除 XwX Deck 为 {0} 写入的「{1}」中转配置，切回官方默认连接。修改前会自动备份当前配置，不会删除对话历史或其他客户端设置。',
        clientLabel,
        providerName,
      ),
      confirmText: t('切回官方'),
      cancelText: t('取消'),
    });
    if (!confirmed) return;
    setRestoringClient(client);
    const finish = () => {
      if (restoreFallbackTimerRef.current !== null) {
        window.clearTimeout(restoreFallbackTimerRef.current);
        restoreFallbackTimerRef.current = null;
      }
      setRestoringClient(current => (current === client ? null : current));
    };
    restoreFallbackTimerRef.current = window.setTimeout(finish, 15_000);
    window.dispatchEvent(new CustomEvent(RESTORE_CLIENT_CONFIG_EVENT, {
      detail: { client, onComplete: finish },
    }));
  }, [confirm, restoringClient]);

  const openReset = React.useCallback(() => {
    setOpen(false);
    window.setTimeout(onOpenReset, 180);
  }, [onOpenReset]);

  const runDoctor = React.useCallback(async () => {
    if (doctorBusy || !bridge.api?.runDoctorCheck) return;
    setDoctorBusy(true);
    setDoctorError('');
    try {
      const report = await bridge.api.runDoctorCheck();
      setDoctorReport(report);
    } catch (failure) {
      setDoctorError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setDoctorBusy(false);
    }
  }, [doctorBusy, bridge.api]);

  const feedbackContextPayload = React.useMemo(() => {
    const base: Record<string, unknown> = feedbackContext ? { ...feedbackContext } : {};
    if (includeCodex) base.includeCodexDiagnostics = true;
    else delete base.includeCodexDiagnostics;
    if (!base.source) {
      base.source = 'repair-center';
    }
    if (currentNotice) {
      base.currentNotice = {
        message: currentNotice.message,
        ...(currentNotice.description ? { description: currentNotice.description } : {}),
        ...(currentNotice.action ? { action: currentNotice.action } : {}),
      };
    }
    if (recentNotice && recentNotice !== currentNotice) {
      base.recentNotice = {
        message: recentNotice.message,
        ...(recentNotice.description ? { description: recentNotice.description } : {}),
        ...(recentNotice.action ? { action: recentNotice.action } : {}),
      };
    }
    const recentToasts = readRecentDiagnosticNotices();
    if (recentToasts.length > 0) {
      base.recentToastErrors = recentToasts.slice(-10);
    }
    if (typeof document !== 'undefined' && typeof window !== 'undefined') {
      const activePage =
        document.querySelector<HTMLElement>('.rail-btn.active')?.dataset.page
        ?? document.querySelector<HTMLElement>('.page.current')?.id?.replace(/^page-/, '')
        ?? 'unknown';
      base.ui = {
        activePage,
        theme: document.documentElement.dataset.theme || 'day',
        language,
        viewport: {
          width: window.innerWidth,
          height: window.innerHeight,
          dpr: window.devicePixelRatio || 1,
        },
      };
    }
    if (doctorReport) {
      base.doctorCheck = doctorReport;
    }
    return base;
  }, [feedbackContext, currentNotice, recentNotice, doctorReport, language, includeCodex]);

  const handleSubmitFeedback = async () => {
    if (submitting || !bridge.api?.submitDiagnosticReport) return;
    setSubmitting(true);
    setSubmitError('');
    try {
      try { window.localStorage.setItem(REPORTER_KEY, reporter.trim()); } catch { /* ignore */ }
      const result = await bridge.api.submitDiagnosticReport({
        note: note.trim(),
        reporter: reporter.trim(),
        context: feedbackContextPayload,
      });
      setSubmitted({ reportId: result.reportId, feishuNotified: result.feishuNotified });
      setIncludeCodex(false);
      setNote('');
      showToast(t('已提交问题反馈（{0}）', result.reportId), 'success');
      void loadMyReports();
    } catch (failure) {
      setSubmitError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setSubmitting(false);
    }
  };

  const handleExportBundle = async () => {
    if (exporting || !bridge.api?.saveDiagnosticBundle) return;
    setExporting(true);
    try {
      try { window.localStorage.setItem(REPORTER_KEY, reporter.trim()); } catch { /* ignore */ }
      const result = await bridge.api.saveDiagnosticBundle({
        note: note.trim(),
        reporter: reporter.trim(),
        context: feedbackContextPayload,
      });
      if (result.saved) {
        setIncludeCodex(false);
        showToast(t('诊断文件已导出'), 'success');
      }
    } catch (failure) {
      showErrorToast(t('导出诊断文件失败'), failure);
    } finally {
      setExporting(false);
    }
  };

  const compactActionLabel = (action: NonNullable<LifecycleNotice['action']>) =>
    action === 'start-trace' ? t('开启') : action === 'stop-trace' ? t('重试')
      : action === 'models' ? t('配置') : action === 'repair-settings' || action === 'repair-codex-config' ? t('修复') : t('查看');

  const renderNoticeActions = (notice: LifecycleNotice): React.ReactNode => {
    const actions = [notice.action, notice.secondaryAction]
      .filter((action, index, values): action is NonNullable<LifecycleNotice['action']> =>
        !!action && action !== 'repair' && values.indexOf(action) === index);
    const showFeedback = Boolean(bridge.api?.submitDiagnosticReport || bridge.api?.saveDiagnosticBundle);
    if (actions.length === 0 && !showFeedback) return null;
    return (
      <span className="repair-notice-actions">
        {actions.map((action, index) => (
          <Button variant="outline"
            type="button"
            className="repair-action-button"
            key={action}
            aria-label={t((index === 0 ? notice.actionLabel : notice.secondaryActionLabel) ?? noticeActionLabel(action))}
            title={t((index === 0 ? notice.actionLabel : notice.secondaryActionLabel) ?? noticeActionLabel(action))}
            onClick={() => {
              setOpen(false);
              runNoticeAction(action);
            }}
          >
            {compactActionLabel(action)}
          </Button>
        ))}
        {showFeedback && (
          <Button variant="ghost" size="sm" type="button" className="provider-text-action repair-notice-feedback"
            onClick={() => openFeedback({ source: 'repair-notice', error: [notice.message, notice.description].filter(Boolean).join('：') })}>
            {t('反馈')}
          </Button>
        )}
      </span>
    );
  };

  const canSubmitOnline = Boolean(bridge.api?.submitDiagnosticReport) && preview?.opsConfigured !== false;
  const showExportFallback = Boolean(bridge.api?.saveDiagnosticBundle) && (!canSubmitOnline || Boolean(submitError));

  return (
    <section className="group repair-entry-group">
      <SidePanel open={open} onOpenChange={next => { setOpen(next); if (!next) setFeedbackOpen(false); }} id="repairCenterSheet" closeId="repairCenterClose" bodyClassName="repair-center-body"
        title={feedbackOpen ? t("问题反馈") : t("诊断与修复")} description={feedbackOpen ? t("自动附带脱敏诊断日志，不含密钥和对话内容") : t("查看当前问题或重置本地数据")} closeLabel={t("关闭诊断与修复")}
        trigger={(
          <SidePanelTrigger render={<button type="button" className="repair-entry" id="repairCenterTrigger" />}>
            <span className="repair-entry-title">{t("诊断与修复")}</span>
            <ChevronRight className="ic repair-entry-chevron" aria-hidden="true" />
          </SidePanelTrigger>
        )}>
        {feedbackOpen ? (
          <div className="repair-feedback">
            <Button variant="ghost" size="sm" type="button" className="provider-text-action repair-feedback-back"
              disabled={submitting || exporting} onClick={() => setFeedbackOpen(false)}>
              <ArrowLeft aria-hidden="true" />{t('返回诊断与修复')}
            </Button>
            {feedbackContext?.error && (
              <p className="provider-field-error repair-feedback-context" role="status">{feedbackContext.error}</p>
            )}
            <label className="repair-feedback-field">
              <span>{t('联系人（可选）')}</span>
              <input className="txt-input" type="text" maxLength={80} value={reporter} disabled={submitting}
                placeholder={t('姓名或飞书，方便联系你跟进')} onChange={event => setReporter(event.target.value)} />
            </label>
            <label className="repair-feedback-field">
              <span>{t('问题说明（可选）')}</span>
              <textarea className="txt-input repair-feedback-textarea" maxLength={2000} rows={4} value={note} disabled={submitting}
                placeholder={t('简述刚才的操作或遇到的情况')} onChange={event => setNote(event.target.value)} />
            </label>
            <div className="flex items-center justify-between gap-3 text-sm">
              <label htmlFor="feedbackCodexDiagnostics">{t('附带 Codex 配置与近 30 分钟的模型请求摘要，并检查 ChatGPT 和 OpenAI 登录站点的连接')}</label>
              <Toggle id="feedbackCodexDiagnostics" checked={includeCodex} disabled={submitting || exporting}
                onToggle={() => setIncludeCodex(value => !value)} />
            </div>
            {submitError && <p className="provider-field-error" role="alert">{submitError}</p>}
            {submitted && (
              <div className="repair-feedback-done" role="status">
                <p>{t('已提交问题反馈（{0}）', submitted.reportId)}{submitted.feishuNotified ? t('，已同步通知开发者') : ''}</p>
              </div>
            )}
            <div className="repair-feedback-actions">
              {showExportFallback && (
                <Button variant={canSubmitOnline ? 'outline' : 'default'} type="button" disabled={submitting || exporting}
                  aria-busy={exporting || undefined}
                  reserveLabel={exporting ? t('导出诊断文件') : t('导出中…')}
                  onClick={() => void handleExportBundle()}>
                  {exporting ? t('导出中…') : t('导出诊断文件')}
                </Button>
              )}
              {canSubmitOnline && (
                <Button variant="default" type="button" disabled={submitting || exporting}
                  aria-busy={submitting || undefined}
                  reserveLabel={submitting ? t('提交反馈') : t('提交中…')}
                  onClick={() => void handleSubmitFeedback()}>
                  {submitting ? t('提交中…') : t('提交反馈')}
                </Button>
              )}
            </div>
          </div>
        ) : (
          <>
            {notices.length > 0 ? (
              <section className="repair-notices" aria-label={t("问题提示")}>
                <p className="repair-recent-label">{t("问题提示")}</p>
                {notices.map((notice, index) => {
                  if (!notice) return null;
                  const noticeActions = renderNoticeActions(notice);
                  const dismissable = notice === recentNotice && notice !== currentNotice;
                  return (
                    <article className="repair-notice" key={`${notice.message}:${notice.description}`}>
                      <span className="repair-action-copy">
                        <h3>{index === 0 && currentNotice ? t('当前问题') : t('最近一次失败')}：{t(notice.message)}</h3>
                        {notice.description ? <p>{t(notice.description)}</p> : null}
                      </span>
                      {(noticeActions || dismissable) && (
                        <div className="repair-notice-controls">
                          {noticeActions}
                          {dismissable ? (
                            <button type="button" className="repair-notice-dismiss"
                              aria-label={t("移除最近一次失败")}
                              onClick={clearLastDiagnosticNotice}>
                              <X className="ic" aria-hidden="true" />
                            </button>
                          ) : null}
                        </div>
                      )}
                    </article>
                  );
                })}
              </section>
            ) : null}
            <TraceIndexRepairSection />
            {bridge.api?.runDoctorCheck && (
              <section className="repair-doctor-section" aria-label={t('运行环境体检')}>
                <div className="repair-action-section">
                  <span className="repair-action-copy">
                    <h3><HelpLabel help={t('按需检查数据目录权限、代理环境、本地端口、工具缓存与客户端状态。')}>{t('运行环境体检')}</HelpLabel></h3>
                  </span>
                  <Button
                    variant="outline"
                    type="button"
                    className="repair-action-button"
                    id="runDoctorCheckBtn"
                    aria-busy={doctorBusy || undefined}
                    disabled={doctorBusy}
                    reserveLabel={doctorBusy ? t(doctorReport ? '重新体检' : '开始体检') : t('检查中…')}
                    onClick={() => void runDoctor()}
                  >
                    {doctorBusy ? t('检查中…') : doctorReport ? t('重新体检') : t('开始体检')}
                  </Button>
                </div>
                {doctorError && (
                  <p className="provider-field-error" role="alert">{doctorError}</p>
                )}
                {doctorReport && (
                  <div className="repair-doctor-list" role="status">
                    {doctorReport.checks.map(item => (
                      <div className="repair-doctor-row" key={item.id} data-status={item.status}>
                        <div className="repair-doctor-head">
                          <span className="repair-doctor-label">{item.label}</span>
                          <span className="repair-doctor-status">
                            {item.status === 'ok' ? t('正常') : item.status === 'warn' ? t('注意') : t('异常')}
                          </span>
                        </div>
                        <p className="repair-doctor-detail">{item.detail}</p>
                        {item.status !== 'ok' && (bridge.api?.submitDiagnosticReport || bridge.api?.saveDiagnosticBundle) && (
                          <Button
                            variant="ghost"
                            size="sm"
                            type="button"
                            className="provider-text-action repair-doctor-feedback"
                            onClick={() => openFeedback({
                              source: `doctor:${item.id}`,
                              error: `${item.label}：${item.detail}`,
                              errorCode: `doctor_${item.status}`,
                            })}
                          >
                            {t('反馈此问题')}
                          </Button>
                        )}
                      </div>
                    ))}
                  </div>
                )}
              </section>
            )}
            {(bridge.api?.submitDiagnosticReport || bridge.api?.saveDiagnosticBundle) && (
              <section className="repair-action-section">
                <span className="repair-action-copy">
                  <h3><HelpLabel help={t("发送脱敏诊断日志给开发者定位问题，或导出诊断文件。")}>{t("问题反馈")}</HelpLabel></h3>
                </span>
                <Button variant="outline" type="button" className="repair-action-button" id="openDiagnosticFeedback"
                  onClick={() => {
                    const activeNotice = currentNotice ?? recentNotice;
                    openFeedback(activeNotice ? {
                      source: currentNotice ? 'repair-center' : 'repair-recent-notice',
                      error: [activeNotice.message, activeNotice.description].filter(Boolean).join('：'),
                    } : { source: 'repair-center' });
                  }}>
                  {t("反馈")}
                </Button>
              </section>
            )}
            {myReports.length > 0 && (
              <section className="repair-doctor-section" aria-label={t('我的近期反馈')}>
                <p className="repair-recent-label">{t('我的近期反馈')}</p>
                <div className="repair-doctor-list">
                  {myReports.map(item => {
                    const statusTone =
                      item.status === 'resolved' || item.status === 'verified'
                        ? 'ok'
                        : item.status === 'open'
                          ? 'error'
                          : 'warn';
                    const statusLabel =
                      item.status === 'open'
                        ? t('待处理')
                        : item.status === 'investigating'
                          ? t('排查中')
                          : item.status === 'fix-pushed'
                            ? t('已推修复')
                            : item.status === 'verified'
                              ? t('已验证')
                              : item.status === 'resolved'
                                ? t('已解决')
                                : t('已关闭');
                    const canResolve = item.status !== 'resolved' && item.status !== 'closed';
                    const canReopen = item.status === 'fix-pushed' || item.status === 'verified' || item.status === 'resolved';
                    const versionHint = item.verifiedVersion
                      ? t('已验证升级至 v{0}', item.verifiedVersion)
                      : item.fixedInVersion
                        ? t('修复版本 v{0}', item.fixedInVersion)
                        : '';
                    return (
                      <div className="repair-doctor-row" key={item.reportId} data-status={statusTone}>
                        <div className="repair-doctor-head">
                          <span className="repair-doctor-label">{item.reportId}</span>
                          <span className="repair-doctor-status">{statusLabel}</span>
                        </div>
                        <p className="repair-doctor-detail">
                          {item.errorSummary}{versionHint ? `（${versionHint}）` : ''}
                        </p>
                        {bridge.api?.confirmDiagnosticReport && (canResolve || canReopen) && (
                          <div className="flex items-center gap-2">
                            {canResolve && (
                              <Button
                                variant="ghost"
                                size="sm"
                                type="button"
                                className="provider-text-action repair-doctor-feedback"
                                disabled={confirmingReportId !== null}
                                onClick={() => void handleConfirmReport(item.reportId, 'resolve')}
                              >
                                {t('已解决')}
                              </Button>
                            )}
                            {canReopen && (
                              <Button
                                variant="ghost"
                                size="sm"
                                type="button"
                                className="provider-text-action"
                                disabled={confirmingReportId !== null}
                                onClick={() => void handleConfirmReport(item.reportId, 'reopen')}
                              >
                                {t('仍复现')}
                              </Button>
                            )}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              </section>
            )}
            {managedClients.map(({ client, provider }) => {
              const clientLabel = client === 'codex' ? 'ChatGPT' : 'Claude';
              const providerName = provider.displayName.trim() || provider.id;
              const isRestoring = restoringClient === client;
              return (
                <section className="repair-action-section" key={client}>
                  <span className="repair-action-copy">
                    <h3>
                      <HelpLabel help={t('当前使用「{0}」。将移除 XwX Deck 写入的第三方中转配置，切回官方默认连接；修改前会自动备份，保留历史记录和无关设置。', providerName)}>
                        {t('{0} 切回官方连接', clientLabel)}
                      </HelpLabel>
                    </h3>
                  </span>
                  <Button
                    variant="outline"
                    type="button"
                    className="repair-action-button"
                    aria-label={t('将 {0} 切回官方连接', clientLabel)}
                    aria-busy={isRestoring || undefined}
                    disabled={restoringClient !== null}
                    reserveLabel={isRestoring ? t('切回官方') : t('切换中…')}
                    onClick={() => void handleRestoreClient(client, clientLabel, providerName)}
                  >
                    {isRestoring ? t('切换中…') : t('切回官方')}
                  </Button>
                </section>
              );
            })}
            <section className="repair-action-section">
              <span className="repair-action-copy">
                <h3><HelpLabel help={t("清除 Deck 数据，客户端配置默认保留。")}>{t("应用数据")}</HelpLabel></h3>
              </span>
              <Button variant="danger-ghost"
                type="button"
                className="repair-reset-button quiet-danger"
                id="resetApplication"
                onClick={openReset}
              >{t("重置")}</Button>
            </section>
          </>
        )}
      </SidePanel>
    </section>
  );
}
