import * as React from 'react';
import { Dialog } from '@base-ui/react/dialog';
import { LoaderCircle, X } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { useScrollFadeRef } from '@/lib/usePageScroll';
import { cn } from '@/lib/utils';
import { t, useLanguage } from '@/lib/i18n';

/** Opens a side panel; use inside `SidePanel` through its `trigger` prop. */
export const SidePanelTrigger = Dialog.Trigger;

interface SidePanelProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly title: React.ReactNode;
  readonly closeLabel: string;
  readonly children: React.ReactNode;
  readonly trigger?: React.ReactNode;
  readonly description?: string;
  readonly id?: string;
  readonly closeId?: string;
  /** `wide` is for forms that need two columns, such as sync model mapping. */
  readonly size?: 'default' | 'wide';
  /** `clear` keeps the page visible for live previews, such as Trace appearance. */
  readonly backdrop?: 'dim' | 'clear';
  /** Save state or other short status, shown before the header buttons. */
  readonly status?: React.ReactNode;
  readonly actions?: React.ReactNode;
  readonly finalFocus?: React.ComponentProps<typeof Dialog.Popup>['finalFocus'];
  readonly bodyRef?: React.Ref<HTMLDivElement>;
  readonly bodyClassName?: string;
}

/** Shared right-side panel with a consistent slide transition. */
export function SidePanel({ open, onOpenChange, title, closeLabel, children, trigger, description, id, closeId,
  size = 'default', backdrop = 'dim', status, actions, finalFocus, bodyRef, bodyClassName }: SidePanelProps): React.ReactElement {
  const scrollFadeRef = useScrollFadeRef('y');
  const setBodyRef = React.useCallback((node: HTMLDivElement | null) => {
    scrollFadeRef(node);
    if (typeof bodyRef === 'function') bodyRef(node);
    else if (bodyRef && 'current' in bodyRef) (bodyRef as React.MutableRefObject<HTMLDivElement | null>).current = node;
  }, [bodyRef, scrollFadeRef]);
  return <Dialog.Root open={open} onOpenChange={onOpenChange}>
    {trigger}
    <Dialog.Portal>
      <Dialog.Backdrop className="side-panel-backdrop" data-clear={backdrop === 'clear' || undefined} />
      <Dialog.Popup className="side-panel" id={id} data-size={size} finalFocus={finalFocus}>
        <header className="side-panel-header">
          <Dialog.Title className="side-panel-title">{title}</Dialog.Title>
          {description ? <Dialog.Description className="sr-only">{description}</Dialog.Description> : null}
          {status}
          {actions}
          <Dialog.Close render={<Button type="button" variant="ghost" size="icon" className="side-panel-close" id={closeId} aria-label={closeLabel} />}>
            <X aria-hidden="true" />
          </Dialog.Close>
        </header>
        <div ref={setBodyRef} className={cn('side-panel-body', bodyClassName)}>{children}</div>
      </Dialog.Popup>
    </Dialog.Portal>
  </Dialog.Root>;
}

export function Spinner({ className, label }: { readonly className?: string; readonly label?: string }): React.ReactElement {
  return <LoaderCircle className={cn('ic spinner', className)} aria-hidden={label ? undefined : true} aria-label={label} />;
}

/** Loading placeholder; it only appears after 150 ms so quick reads do not flash. */
export function SidePanelLoading({ label }: { readonly label: string }): React.ReactElement {
  return <div className="side-panel-loading" role="status"><Spinner label={label} /></div>;
}

export function SidePanelPlaceholder({ children, onRetry }: { readonly children: React.ReactNode; readonly onRetry?: () => void }): React.ReactElement {
  useLanguage();
  return <div className="side-panel-placeholder">
    <span>{children}</span>
    {onRetry ? <Button type="button" variant="ghost" size="sm" onClick={onRetry}>{t('重试')}</Button> : null}
  </div>;
}

export type SaveState = 'idle' | 'saving' | 'saved' | 'failed';

/** Tracks immediate saves. The latest finished save decides the shown result. */
export function useSaveStatus(): { readonly state: SaveState; readonly track: (work: Promise<unknown>) => Promise<boolean> } {
  const [state, setState] = React.useState<SaveState>('idle');
  const pending = React.useRef(0);
  const timer = React.useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  React.useEffect(() => () => clearTimeout(timer.current), []);
  const track = React.useCallback(async (work: Promise<unknown>) => {
    pending.current++;
    clearTimeout(timer.current);
    setState('saving');
    let ok = false;
    try { ok = (await work) !== false; } catch { ok = false; }
    pending.current--;
    if (pending.current === 0) {
      setState(ok ? 'saved' : 'failed');
      if (ok) timer.current = setTimeout(() => setState('idle'), 1500);
    }
    return ok;
  }, []);
  return { state, track };
}

export function SaveStatus({ state, onRetry }: { readonly state: SaveState; readonly onRetry?: () => void }): React.ReactElement | null {
  useLanguage();
  if (state === 'idle') return null;
  return <span className="side-panel-status" role="status" data-state={state}>
    {state === 'saving' ? t('保存中…') : state === 'saved' ? t('已保存') : t('未保存')}
    {state === 'failed' && onRetry ? <button type="button" className="side-panel-retry" onClick={onRetry}>{t('重试')}</button> : null}
  </span>;
}
