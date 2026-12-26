import { Button } from '@/components/ui/button';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import * as React from 'react';
import { useBridge } from '@/bridge/store';
import { t, useLanguage } from '@/lib/i18n';
import { showErrorToast, showToast } from '@/lib/toast';
import { normalizeErrorMessage } from '../../../shared/errors';
import type { StorageMigrationProgress } from '../../../shared/storageMigration';
import { DataMigrationProgress } from './DataMigrationProgress';
import { useConfirm } from '@/components/ui/confirm-dialog';

const INITIAL: StorageMigrationProgress = { phase: 'scanning', percent: 0, completedFiles: 0, totalFiles: 0 };
export function StorageMigrationPrompt(): React.ReactElement {
  useLanguage();
  const { api, booted } = useBridge();
  const confirm = useConfirm();
  const inspected = React.useRef(false);
  const alive = React.useRef(true);
  const [destination, setDestination] = React.useState('');
  const [progress, setProgress] = React.useState<StorageMigrationProgress | null>(null);
  const [failure, setFailure] = React.useState('');
  React.useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const migrate = React.useCallback(async (repair = false) => {
    setFailure(''); setProgress(INITIAL);
    const off = api.onStorageMigrationProgress?.(value => { if (alive.current) setProgress(value); });
    try {
      const result = await api.migrateStorage!(repair);
      const report = (result as typeof result & { storageMigrationResult?: { cleanupPending?: number; skipped?: number; failed?: unknown[]; keptCurrentLocation?: boolean; repairError?: string } }).storageMigrationResult;
      const pending = report?.cleanupPending ?? 0;
      const unfinished = (report?.skipped ?? 0) + (report?.failed?.length ?? 0);
      if (report?.keptCurrentLocation) showToast(t('目标目录无法写入，已继续使用当前位置，不再提示迁移。原因：{0}', report.repairError || t('未知')), 'warning');
      else if (repair) showToast(report?.repairError ? `${t('已自动修复并完成数据迁移。')}${report.repairError}` : t('已自动修复并完成数据迁移。'), report?.repairError ? 'warning' : 'success');
      if (result.warning) showToast(result.warning, 'warning');
      if (unfinished > 0) showToast(t('数据目录已切换，{0} 个无法读取或写入的文件保留在原位置。', unfinished), 'warning');
      if (pending > 0) showToast(t('数据已迁移，{0} 个被占用的原文件稍后可手动删除。', pending), 'warning');
      if (alive.current) setProgress(null);
    } catch (error) {
      if (!alive.current) return;
      // Repair must never leave the dialog open: report the real cause and continue.
      if (repair) { setProgress(null); showErrorToast(t('自动修复未能迁移，已继续使用当前位置'), error); }
      else setFailure(normalizeErrorMessage(error));
    }
    finally { off?.(); }
  }, [api]);
  React.useEffect(() => {
    if (!booted || inspected.current || !api.inspectStorageMigration || !api.migrateStorage) return;
    let observer: MutationObserver | null = null;
    let timer: ReturnType<typeof setInterval> | null = null;
    const stopWatching = () => {
      if (timer) { clearInterval(timer); timer = null; }
      if (observer) { observer.disconnect(); observer = null; }
    };
    const inspect = async () => {
      if (inspected.current || document.querySelector('#onboarding-setup')) return;
      inspected.current = true;
      try {
        const plan = await api.inspectStorageMigration!();
        if (plan?.deferred) {
          // Onboarding is already gone; disconnect MutationObserver so DOM
          // mutations do not trigger an IPC storm while deferred.
          if (observer) { observer.disconnect(); observer = null; }
          inspected.current = false;
          return;
        }
        stopWatching();
        if (!plan || !alive.current) return;
        setDestination(plan.destination);
        const agreed = await confirm({
          title: t('迁移数据目录？'),
          body: t('将默认 Trace、运行日志和备份移动到安装目录下的 {0}。校验完成后才切换目录，已有自定义目录保留。选择稍后处理会继续使用当前位置。', plan.destination),
          confirmText: t('迁移'), cancelText: t('稍后处理'), size: 'wide'
        });
        if (agreed && alive.current) await migrate();
      } catch (error) {
        stopWatching();
        if (alive.current) showErrorToast(t('无法检查数据目录'), error);
      }
    };
    observer = new MutationObserver(() => { void inspect(); });
    observer.observe(document.body, { childList: true, subtree: true });
    timer = setInterval(() => { void inspect(); }, 2000);
    void inspect();
    return stopWatching;
  }, [api, booted, confirm, migrate]);
  return <DataMigrationProgress title={failure ? t('数据迁移未完成') : t('正在整理数据目录')} description={t('Trace、运行日志和备份迁移至 {0}。校验完成后自动切换，配置和自定义目录保留。', destination)} progress={progress} phase={t('正在迁移并校验数据')}>
    {failure && <><InlineErrorNotice className="provider-field-error" message={failure} source="storage-migration" errorCode="storage_migration_failed" /><div className="data-migration-actions">
      <Button variant="outline" onClick={() => setProgress(null)}>{t('稍后处理')}</Button>
      <Button variant="danger" onClick={() => { void migrate(true); }}>{t('自动修复')}</Button>
    </div></>}
  </DataMigrationProgress>;
}
