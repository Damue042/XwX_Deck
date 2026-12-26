import * as React from 'react';
import { Meter, MeterTrack, MeterIndicator } from '@/components/ui/meter';
import { HoverTip } from '@/components/ui/help-label';
import { t, useLanguage } from '@/lib/i18n';
import type { SubscriptionAccount } from '../../../shared/subscriptionAccounts';

const validRemaining = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= 100;
const MINUTE_MS = 60_000;
const HOUR_MS = 3_600_000;
const DAY_MS = 86_400_000;

export function hasAccountQuota(account: SubscriptionAccount, summaryFallback = false): boolean {
  return !!account.quotaDetails?.windows.some(window => validRemaining(window.remainingPercent)) || summaryFallback && validRemaining(account.quota?.remainingPercent);
}

export function resetDate(seconds: number | null | undefined, nowMs = Date.now(), locale?: string): string {
  if (!seconds || !Number.isFinite(seconds)) return '';
  const date = new Date(seconds * 1000);
  const now = new Date(nowMs);
  const resolvedLocale = locale || (typeof document !== 'undefined' && document.documentElement.lang) || undefined;
  return new Intl.DateTimeFormat(resolvedLocale, { year: date.getFullYear() !== now.getFullYear() ? 'numeric' : undefined, month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }).format(date);
}

function resetClock(date: Date): string {
  return `${String(date.getHours()).padStart(2, '0')}:${String(date.getMinutes()).padStart(2, '0')}`;
}

export function formatResetCountdown(seconds: number | null | undefined, nowMs = Date.now()): string {
  if (!seconds || !Number.isFinite(seconds)) return '';
  const targetMs = seconds * 1000;
  const diffMs = targetMs - nowMs;
  if (diffMs < MINUTE_MS) return t('即将重置');
  if (diffMs < HOUR_MS) return t('{0} 分钟后重置', Math.floor(diffMs / MINUTE_MS));
  const now = new Date(nowMs);
  const target = new Date(targetMs);
  const startOfDay = (date: Date): number => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  const dayDiff = Math.round((startOfDay(target) - startOfDay(now)) / DAY_MS);
  if (dayDiff <= 0) return t('{0} 小时后重置', Math.min(23, Math.max(1, Math.round(diffMs / HOUR_MS))));
  const clock = resetClock(target);
  if (dayDiff === 1) return t('明天 {0} 重置', clock);
  return t('{0} 天后 {1} 重置', dayDiff, clock);
}

export function ChatgptQuota({ account, children, errorAction, summaryFallback = false, loading = false, active = true }: { account: SubscriptionAccount; children?: React.ReactNode; errorAction?: React.ReactNode; summaryFallback?: boolean; loading?: boolean; active?: boolean }): React.ReactElement {
  const language = useLanguage();
  let windows = (account.quotaDetails?.windows ?? []).filter(window => validRemaining(window.remainingPercent));
  // Other services currently provide a real aggregate only. Do not invent cycles.
  const quota = account.quota;
  if (summaryFallback && !windows.length && quota && validRemaining(quota.remainingPercent)) {
    windows = [{ limitId: '', window: 'summary', remainingPercent: quota.remainingPercent, usedPercent: 100 - quota.remainingPercent, resetsAt: quota.resetsAt, windowSeconds: null }];
  }
  const hasReset = windows.some(window => typeof window.resetsAt === 'number' && Number.isFinite(window.resetsAt) && window.resetsAt > 0);
  const [nowMs, setNowMs] = React.useState(() => Date.now());
  React.useEffect(() => {
    if (!active || !hasReset) return;
    const syncNow = () => { if (typeof document === 'undefined' || !document.hidden) setNowMs(Date.now()); };
    syncNow();
    const timer = window.setInterval(syncNow, MINUTE_MS);
    const onVisibility = () => { if (!document.hidden) setNowMs(Date.now()); };
    window.addEventListener('focus', syncNow);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('focus', syncNow);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [active, hasReset]);
  return <div className="account-quota" data-window-count={windows.length} title={account.quotaCached ? t('上次读取的额度') : undefined}>
    {windows.map((window, index) => {
      const seconds = window.windowSeconds;
      const duration = seconds === 18000 ? t('5h 限额') : seconds === 604800 ? t('每周限额') : seconds && seconds > 0 && Number.isFinite(seconds) ? seconds % 86400 === 0 ? t('{0} 天', seconds / 86400) : seconds % 3600 === 0 ? t('{0} 小时', seconds / 3600) : seconds % 60 === 0 ? t('{0} 分钟', seconds / 60) : t('{0} 秒', seconds) : t('额度窗口');
      const bucket = window.normalModelSlug || window.limitName || window.limitId;
      const name = window.window === 'summary' ? t('套餐额度') : !bucket || window.limitId === 'codex' ? duration : `${bucket} ${duration}`;
      const resetSummary = formatResetCountdown(window.resetsAt, nowMs);
      const exactReset = window.resetsAt ? t('{0} 重置', resetDate(window.resetsAt, nowMs, language)) : '';
      return <div className="quota-window" key={`${window.limitId}:${window.window}:${index}`}>
        <div className="quota-label">
          <span>{name}</span>
          {resetSummary ? <HoverTip content={exactReset} side="top" align="end"><span className="quota-reset" tabIndex={0}>{resetSummary}</span></HoverTip> : null}
        </div>
        <Meter value={window.remainingPercent!} aria-label={`${account.label} ${name}`}><MeterTrack className="quota-track"><MeterIndicator className="quota-indicator" /></MeterTrack></Meter>
      </div>;
    })}
    {!windows.length && !account.quotaError && <p className="subscription-quota-empty" role="status">{t(loading ? '刷新中…' : '额度未知')}</p>}
    {account.quotaError && (
      errorAction
        ? <div className="official-chatgpt-error-row"><p className="provider-field-error" role="status">{account.quotaError}</p>{errorAction}</div>
        : <p className="provider-field-error" role="status">{account.quotaError}</p>
    )}
    {children}
  </div>;
}
