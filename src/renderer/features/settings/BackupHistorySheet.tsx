import * as React from 'react';
import { ChevronRight, FolderOpen } from 'lucide-react';
import { SidePanel, SidePanelLoading, SidePanelPlaceholder, SidePanelTrigger } from '@/components/ui/side-panel';
import { Button } from '@/components/ui/button';
import { HoverTip } from '@/components/ui/help-label';
import { useConfirm } from '@/components/ui/confirm-dialog';
import { useBridge } from '@/bridge/store';
import type { BackupRecord } from '@/bridge/types';
import { t, useLanguage } from '@/lib/i18n';
import { OPEN_BACKUPS_EVENT, closeToast, openBackups, showErrorToast, showToast } from '@/lib/toast';

export function BackupHistorySheet(): React.ReactElement {
  const language = useLanguage();
  const bridge = useBridge();
  const confirm = useConfirm();
  const [open, setOpen] = React.useState(false);
  const [records, setRecords] = React.useState<readonly BackupRecord[]>([]);
  const [selectedPath, setSelectedPath] = React.useState<string>();
  const [expandedId, setExpandedId] = React.useState<string | null>(null);
  const [loading, setLoading] = React.useState(false);
  const [failed, setFailed] = React.useState(false);
  const [busy, setBusy] = React.useState(false);
  const [openingId, setOpeningId] = React.useState<string | null>(null);
  const generation = React.useRef(0);
  const trigger = React.useRef<HTMLButtonElement>(null);
  const body = React.useRef<HTMLDivElement>(null);
  const load = React.useCallback(async () => {
    const current = ++generation.current;
    setLoading(true); setFailed(false);
    try {
      const rows = await bridge.api.getBackupHistory();
      if (current === generation.current) setRecords(rows);
    } catch {
      if (current === generation.current) setFailed(true);
    } finally {
      if (current === generation.current) setLoading(false);
    }
  }, [bridge.api]);
  React.useEffect(() => {
    if (open) void load();
    else setExpandedId(null);
    return () => { generation.current++; };
  }, [open, load]);
  React.useEffect(() => {
    const show = (event: Event) => {
      setSelectedPath((event as CustomEvent<string | undefined>).detail);
      setOpen(true);
    };
    window.addEventListener(OPEN_BACKUPS_EVENT, show);
    return () => window.removeEventListener(OPEN_BACKUPS_EVENT, show);
  }, []);
  React.useLayoutEffect(() => {
    const record = records.find(item => item.path === selectedPath);
    const container = body.current;
    const row = record && container?.querySelector<HTMLElement>(`[data-backup-id="${record.id}"]`);
    if (!row || !container) return;
    setExpandedId(record.id);
    const a = row.getBoundingClientRect(), b = container.getBoundingClientRect();
    if (a.top < b.top || a.bottom > b.bottom) container.scrollTop += a.top - b.top;
  }, [records, selectedPath]);
  const openFolder = async (record?: BackupRecord) => {
    if (openingId) return;
    setOpeningId(record?.id ?? 'directory');
    if (record) setSelectedPath(record.path);
    try {
      const result = await bridge.api.openBackupFolder(record?.id);
      if (record && result?.selected !== true) showToast(
        t('未能选中备份：{0}', record.path.split(/[\\/]/).pop()),
        'info', 'backup-location',
        { actionProps: { children: t('复制路径'), onClick: () => void copyPath(record) } }
      );
      else if (record) closeToast('backup-location');
    }
    catch (error) { showErrorToast(t('无法打开备份位置'), error); }
    finally { setOpeningId(null); }
  };
  const copyPath = async (record: BackupRecord) => {
    try { await bridge.api.copyText(record.path); showToast(t('备份路径已复制'), 'success'); }
    catch (error) { showErrorToast(t('无法复制备份路径'), error); }
  };
  const restoreState = (record: BackupRecord): NonNullable<BackupRecord['restoreState']> => {
    return record.restoreState ?? (record.canRestore ? 'ready' : 'unsupported');
  };
  const restoreExplanation = (record: BackupRecord): string => {
    switch (restoreState(record)) {
      case 'invalid-backup': return t('备份格式已损坏，无法恢复');
      case 'unsafe-target': return t('配置位置异常，请检查目录或链接');
      default: return t('仅作留底查看，不支持一键恢复');
    }
  };
  const locale = language === 'zh-CN' ? 'zh-CN' : language;
  const day = (at: number) => {
    const date = new Date(at), today = new Date(), yesterday = new Date();
    yesterday.setDate(yesterday.getDate() - 1);
    if (date.toDateString() === today.toDateString()) return t('今天');
    if (date.toDateString() === yesterday.toDateString()) return t('昨天');
    return date.toLocaleDateString(locale, { year: date.getFullYear() === today.getFullYear() ? undefined : 'numeric', month: 'short', day: 'numeric' });
  };
  const clock = (at: number) => new Date(at).toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit', hour12: false });
  const recordSubtitle = (record: BackupRecord): string => {
    const reason = record.reason ? t(record.reason) : '';
    const summary = record.summary ?? '';
    if (reason && summary) return `${reason}，${summary}`;
    return summary || reason;
  };
  const restore = async (record: BackupRecord) => {
    const when = `${day(record.createdAt)} ${clock(record.createdAt)}`;
    const bodyText = record.summary
      ? t('将恢复为「{0}」。恢复前会自动备份当前配置，数据目录保持不变。', record.summary)
      : t('将替换当前配置，并先备份现有文件。数据位置保持不变。');
    if (busy || !await confirm({ title: t('恢复{0}（{1}）？', t(record.title), when), body: bodyText, confirmText: t('确认恢复'), cancelText: t('取消') })) return;
    setBusy(true);
    try {
      const result = await bridge.api.restoreBackup(record);
      const [runtime, providers, codexConfig] = await Promise.allSettled([bridge.api.getState(), bridge.api.getProviders(), bridge.api.getCodexConfig()]);
      bridge.patch({
        ...(runtime.status === 'fulfilled' ? { runtime: runtime.value } : {}),
        ...(providers.status === 'fulfilled' ? { providers: providers.value } : {}),
        ...(codexConfig.status === 'fulfilled' ? { codexConfig: codexConfig.value } : {}),
      });
      window.dispatchEvent(new Event('xwxdeck:metadata-changed'));
      void bridge.api.getModelClients?.().then(modelClients => bridge.patch({ modelClients })).catch(() => undefined);
      await load();
      showToast(t('配置已恢复'), result.warning ? 'warning' : 'success', undefined, {
        ...(result.warning ? { description: result.warning } : {}),
        actionProps: result.backupPath ? { children: t('查看备份'), onClick: () => openBackups(result.backupPath ?? undefined) } : undefined,
      });
    } catch (error) { showErrorToast(t('恢复备份失败'), error); }
    finally { setBusy(false); }
  };
  return <section className="group repair-entry-group">
    <SidePanel open={open} onOpenChange={setOpen} id="backupsSheet" finalFocus={trigger} bodyRef={body} bodyClassName="backup-history-body"
      title={t('备份')} description={t('修改、导入或重置配置前自动保存的副本，可点开核对内容后一键恢复')} closeLabel={t('关闭备份')}
      trigger={<SidePanelTrigger ref={trigger} type="button" className="repair-entry" id="backupEntry" onClick={() => setSelectedPath(undefined)}>
        <span className="repair-entry-title">{t('备份')}</span><ChevronRight className="ic repair-entry-chevron" aria-hidden="true" />
      </SidePanelTrigger>}
      actions={<HoverTip content={t('打开备份目录')} disabled={openingId !== null}><Button type="button" variant="ghost" size="icon" aria-label={t('打开备份目录')} disabled={openingId !== null} aria-busy={openingId === 'directory'} onClick={() => void openFolder()}><FolderOpen className="ic" aria-hidden="true" /></Button></HoverTip>}>
            {loading ? <SidePanelLoading label={t('正在读取备份')} /> : failed ? <SidePanelPlaceholder onRetry={() => void load()}>{t('无法读取备份')}</SidePanelPlaceholder> : records.length === 0 ? <SidePanelPlaceholder>{t('暂无备份')}</SidePanelPlaceholder> : records.map((record, index) => {
              const state = restoreState(record);
              const canRestore = state === 'ready' && record.canRestore;
              const expanded = expandedId === record.id;
              const subtitle = recordSubtitle(record);
              const details = record.details ?? [];
              return <React.Fragment key={record.id}>
                {(!index || day(records[index - 1].createdAt) !== day(record.createdAt)) && <p className="backup-day">{day(record.createdAt)}</p>}
                <article className="backup-record backup-record-card" data-backup-id={record.id} data-selected={record.path === selectedPath || undefined} data-expanded={expanded || undefined}>
                  <div className="backup-record-row">
                    <button type="button" className="backup-record-toggle" aria-expanded={expanded}
                      onClick={() => setExpandedId(current => current === record.id ? null : record.id)}>
                      <ChevronRight className="backup-record-chevron" size={14} aria-hidden="true" />
                      <span className="backup-record-copy">
                        <span className="backup-record-heading">
                          <span className="backup-record-name">{t(record.title)}</span>
                          <time dateTime={new Date(record.createdAt).toISOString()}>{clock(record.createdAt)}</time>
                        </span>
                        {subtitle && <span className="backup-record-summary">{subtitle}</span>}
                      </span>
                    </button>
                    <span className="backup-record-actions">
                      {canRestore && !record.isCurrent ? (
                        <Button type="button" variant="ghost" size="sm" className="provider-text-action" disabled={busy}
                          aria-label={t('恢复{0}', t(record.title))}
                          onClick={() => void restore(record)}>{t('恢复')}</Button>
                      ) : canRestore && record.isCurrent ? (
                        <span className="backup-record-status">{t('与当前一致')}</span>
                      ) : (
                        <Button type="button" variant="ghost" size="sm" className="provider-text-action" disabled={openingId !== null}
                          title={restoreExplanation(record)}
                          onClick={() => void openFolder(record)}>{t('打开位置')}</Button>
                      )}
                    </span>
                  </div>
                  {expanded && (
                    <div className="backup-record-details">
                      {details.length > 0 ? (
                        <ul className="backup-detail-list">
                          {details.map((line, i) => <li key={i}>{line}</li>)}
                        </ul>
                      ) : (
                        <p className="backup-detail-empty">{!canRestore ? restoreExplanation(record) : t('包含该时刻的完整配置文件')}</p>
                      )}
                      {canRestore && (
                        <div className="backup-detail-footer">
                          <Button type="button" variant="ghost" size="sm" className="provider-text-action" disabled={openingId !== null}
                            onClick={() => void openFolder(record)}>{t('打开文件位置')}</Button>
                        </div>
                      )}
                    </div>
                  )}
                </article>
              </React.Fragment>;
            })}
    </SidePanel>
  </section>;
}
