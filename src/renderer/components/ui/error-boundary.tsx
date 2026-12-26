import * as React from 'react';
import { Button } from '@/components/ui/button';
import { t } from '@/lib/i18n';

function triggerDiagnosticFeedback(detail: {
  readonly source?: string;
  readonly error?: string;
  readonly errorCode?: string;
  readonly stack?: string;
  readonly componentStack?: string;
}): void {
  if (typeof window === 'undefined') return;
  window.dispatchEvent(new CustomEvent('xwxdeck:navigate', { detail: 'settings' }));
  window.dispatchEvent(new CustomEvent('xwxdeck:open-feedback', { detail }));
}

function trimLines(value: string | undefined, maxLines = 8, maxChars = 1200): string | undefined {
  if (!value) return undefined;
  const trimmed = value
    .split('\n')
    .map(line => line.trimEnd())
    .filter(Boolean)
    .slice(0, maxLines)
    .join('\n')
    .slice(0, maxChars);
  return trimmed || undefined;
}

export interface ErrorBoundaryProps {
  readonly scope: 'app' | 'page' | 'tool';
  readonly moduleId?: string;
  readonly title?: string;
  readonly children: React.ReactNode;
  readonly secondaryActionLabel?: string;
  readonly onSecondaryAction?: () => void | Promise<void>;
  readonly onError?: (error: Error, info: React.ErrorInfo) => void;
  readonly resetKey?: string | number;
}

interface State {
  readonly error: Error | null;
  readonly componentStack?: string;
  readonly busy: boolean;
}

export class ErrorBoundary extends React.Component<ErrorBoundaryProps, State> {
  state: State = { error: null, componentStack: undefined, busy: false };

  static getDerivedStateFromError(error: Error): Partial<State> {
    return { error };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo): void {
    const componentStack = trimLines(info.componentStack ?? undefined);
    const stack = trimLines(error.stack);
    this.setState({ componentStack });
    try {
      const record = (window as {
        xwxDeck?: {
          recordFrontendDiagnostic?: (payload: {
            category?: string;
            event?: string;
            level?: 'info' | 'warning' | 'error';
            summary?: string;
            detail?: Record<string, unknown>;
          }) => Promise<unknown>;
        };
      }).xwxDeck?.recordFrontendDiagnostic;
      if (typeof record === 'function') {
        void record({
          category: 'ui-boundary',
          event: 'render_crash',
          level: 'error',
          summary: `${this.props.scope}:${this.props.moduleId ?? 'ui'} ${error.message || 'render error'}`,
          detail: {
            scope: this.props.scope,
            moduleId: this.props.moduleId ?? 'ui',
            name: error.name,
            ...(stack ? { stack } : {}),
            ...(componentStack ? { componentStack } : {}),
          },
        }).catch(() => undefined);
      }
    } catch {
      // Ignore diagnostic recording failures inside error boundary.
    }
    this.props.onError?.(error, info);
  }

  componentDidUpdate(prevProps: ErrorBoundaryProps): void {
    if (this.state.error && prevProps.resetKey !== this.props.resetKey) {
      this.setState({ error: null, busy: false });
    }
  }

  private handleRetry = (): void => {
    this.setState({ error: null, busy: false });
  };

  private handleSecondary = (): void => {
    const fn = this.props.onSecondaryAction;
    if (!fn || this.state.busy) return;
    this.setState({ busy: true });
    Promise.resolve(fn()).finally(() => {
      this.setState({ error: null, busy: false });
    });
  };

  render(): React.ReactNode {
    const { error, busy } = this.state;
    if (!error) return this.props.children;
    const heading =
      this.props.title ??
      (this.props.scope === 'tool'
        ? t('当前工具界面加载异常')
        : this.props.scope === 'page'
          ? t('当前页面显示异常')
          : t('界面渲染遇到异常'));
    const detail = error.message || t('发生了未预期的渲染错误');
    return (
      <div className="xwx-error-boundary" role="alert" data-scope={this.props.scope}>
        <div className="xwx-error-boundary-card">
          <h3 className="xwx-error-boundary-title">{heading}</h3>
          <p className="xwx-error-boundary-detail">{detail}</p>
          <div className="xwx-error-boundary-actions">
            <Button variant="default" size="sm" type="button" onClick={this.handleRetry} disabled={busy}>
              {t('重试')}
            </Button>
            {this.props.onSecondaryAction && this.props.secondaryActionLabel && (
              <Button variant="ghost" size="sm" type="button" onClick={this.handleSecondary} disabled={busy}>
                {busy ? t('处理中…') : this.props.secondaryActionLabel}
              </Button>
            )}
            <Button
              variant="ghost"
              size="sm"
              type="button"
              className="provider-text-action"
              onClick={() =>
                triggerDiagnosticFeedback({
                  source: `${this.props.scope}:${this.props.moduleId ?? 'ui'}`,
                  error: `${heading}：${detail}`,
                  errorCode: 'ui_render_crash',
                  stack: trimLines(error.stack),
                  componentStack: this.state.componentStack,
                })
              }
            >
              {t('反馈此问题')}
            </Button>
          </div>
        </div>
      </div>
    );
  }
}
