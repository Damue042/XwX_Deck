import * as React from 'react';
import { Button } from '@/components/ui/button';
import { t } from '@/lib/i18n';

function triggerDiagnosticFeedback(detail: {
  readonly source?: string;
  readonly error?: string;
  readonly errorCode?: string;
  readonly eventId?: string;
}): void {
  if (typeof window === 'undefined') return;
  window.dispatchEvent(new CustomEvent('xwxdeck:navigate', { detail: 'settings' }));
  window.dispatchEvent(new CustomEvent('xwxdeck:open-feedback', { detail }));
}

export interface InlineErrorNoticeProps {
  readonly message: string;
  readonly source: string;
  readonly errorCode?: string;
  readonly eventId?: string;
  readonly actionLabel?: string;
  readonly onAction?: () => void;
  readonly actionDisabled?: boolean;
  readonly className?: string;
}

/**
 * Paper-ink inline error row: one clear reason, at most one targeted recovery action,
 * and a consistent "Report issue" trigger with no pill badges.
 */
export function InlineErrorNotice({
  message,
  source,
  errorCode,
  eventId,
  actionLabel,
  onAction,
  actionDisabled,
  className,
}: InlineErrorNoticeProps): React.ReactElement | null {
  const text = message.trim();
  if (!text) return null;
  return (
    <div className={className ? `xwx-inline-error ${className}` : 'xwx-inline-error'} role="alert">
      <span className="xwx-inline-error-text">{text}</span>
      <span className="xwx-inline-error-actions">
        {actionLabel && onAction && (
          <Button
            variant="ghost"
            size="sm"
            type="button"
            className="provider-text-action"
            disabled={actionDisabled}
            onClick={onAction}
          >
            {actionLabel}
          </Button>
        )}
        <Button
          variant="ghost"
          size="sm"
          type="button"
          className="provider-text-action"
          onClick={() =>
            triggerDiagnosticFeedback({
              source,
              error: text,
              errorCode,
              eventId,
            })
          }
        >
          {t('反馈此问题')}
        </Button>
      </span>
    </div>
  );
}
