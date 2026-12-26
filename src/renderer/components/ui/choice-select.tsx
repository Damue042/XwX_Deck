import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import { Select } from '@base-ui/react/select';
import { Check, ChevronDown } from 'lucide-react';

export interface ChoiceItem { readonly id: string; readonly label: React.ReactNode; readonly hint?: string; readonly disabled?: boolean; }

export interface ChoiceFooterAction {
  readonly id?: string;
  readonly label: string;
  readonly icon?: React.ReactNode;
  readonly hint?: string;
  readonly onClick: (trigger: HTMLButtonElement | null) => void;
}

/** Button-based selection: never focuses an editable search field. */
export function ChoiceSelect({ id, label, value, items, selectedLabel, placeholder = t('请选择'), disabled, onChange, menuClassName = '', variant = 'field', onOpen, emptyLabel = t('暂无已添加的服务'), footerActions }: {
  id?: string; label?: string; value: string | null; items: readonly ChoiceItem[];
  placeholder?: string; disabled?: boolean; onChange: (id: string) => void;
  menuClassName?: string;
  selectedLabel?: React.ReactNode;
  variant?: 'field' | 'inline';
  onOpen?: () => void;
  emptyLabel?: string;
  footerActions?: readonly ChoiceFooterAction[];
}): React.ReactElement {
  useLanguage();
  const [open, setOpen] = React.useState(false);
  const actions = React.useRef<Select.Root.Actions | null>(null);
  const triggerRef = React.useRef<HTMLButtonElement | null>(null);
  const suppressReturnFocus = React.useRef(false);
  const previouslyOpen = React.useRef(false);
  React.useEffect(() => {
    // Keep a short fallback unmount so inactive WebKit windows still release
    // pointer/focus capture even if transitionend never fires, while letting
    // normal closes play their exit transition.
    if (previouslyOpen.current && !open) {
      const reduced = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
      if (reduced) {
        actions.current?.unmount();
      } else {
        const timer = window.setTimeout(() => actions.current?.unmount(), 200);
        previouslyOpen.current = open;
        return () => window.clearTimeout(timer);
      }
    }
    previouslyOpen.current = open;
    return undefined;
  }, [open]);
  const selected = items.find(item => item.id === value);
  const hasFooter = !!footerActions?.length;
  return <Select.Root open={open} onOpenChange={next => { if (next) suppressReturnFocus.current = false; setOpen(next); if (next) onOpen?.(); }} actionsRef={actions} value={value} onValueChange={next => { if (next !== null) onChange(next); }} disabled={disabled}>
    <Select.Trigger ref={triggerRef} id={id} className={`xwx-choice-trigger${variant === 'inline' ? ' xwx-choice-inline-trigger' : ''}`} aria-label={label} title={selected?.hint}>
      <span className="xwx-choice-value">{selectedLabel ?? selected?.label ?? placeholder}</span><Select.Icon className="xwx-choice-icon"><ChevronDown className="size-4" aria-hidden="true" /></Select.Icon>
    </Select.Trigger>
    <Select.Portal><Select.Positioner className={`xwx-choice-positioner ${menuClassName}${variant === 'inline' ? ' xwx-choice-inline-positioner' : ''}`} side="bottom" align="end" alignOffset={variant === 'inline' ? -9 : 0} sideOffset={variant === 'inline' ? 3 : 4} alignItemWithTrigger={false} collisionPadding={{ top: 41, right: 5, bottom: 5, left: 5 }} collisionAvoidance={{ side: 'flip', align: 'shift', fallbackAxisSide: 'none' }}>
      <Select.Popup className={`xwx-combobox-popup xwx-choice-popup${hasFooter ? ' has-footer' : ''}`} finalFocus={() => !suppressReturnFocus.current}><Select.List className="xwx-choice-list">
        {items.map(item => <Select.Item className="xwx-combobox-item xwx-choice-item" value={item.id} key={item.id} title={item.hint ?? (variant === 'inline' && typeof item.label === 'string' ? item.label : undefined)} disabled={item.disabled}>
          <Select.ItemIndicator className="xwx-choice-indicator"><Check size={14} aria-hidden="true" /></Select.ItemIndicator>
          <Select.ItemText className="xwx-choice-text">{item.label}</Select.ItemText>
        </Select.Item>)}
        {!items.length && <div className="xwx-choice-empty">{emptyLabel}</div>}
      </Select.List>
      {hasFooter && <div className="xwx-choice-footer">
        {footerActions!.map((action, index) => <button key={action.id ?? index} type="button" className="xwx-choice-footer-action"
          data-choice-action={action.id} title={action.hint}
          onClick={() => { suppressReturnFocus.current = true; setOpen(false); action.onClick(triggerRef.current); }}>
          <span className="xwx-choice-footer-icon" aria-hidden="true">{action.icon}</span>
          <span className="xwx-choice-footer-label">{action.label}</span>
        </button>)}
      </div>}</Select.Popup>
    </Select.Positioner></Select.Portal>
  </Select.Root>;
}
