import * as React from 'react';
import { Tooltip } from '@base-ui/react/tooltip';

export type HoverTipSide = 'top' | 'bottom' | 'left' | 'right';
export type HoverTipAlign = 'start' | 'center' | 'end';

/**
 * Shared hover/focus tooltip powered by Base UI Tooltip.
 * Inherits the global Tooltip.Provider warmup group (0 ms adjacent switch)
 * and suppresses rendering completely when disabled or empty.
 */
export function HoverTip({
  children,
  content,
  side = 'top',
  align = 'center',
  sideOffset = 8,
  disabled = false,
  delay,
}: {
  children: React.ReactElement;
  content: string | React.ReactElement | null | undefined;
  side?: HoverTipSide;
  align?: HoverTipAlign;
  sideOffset?: number;
  disabled?: boolean;
  delay?: number;
}): React.ReactElement {
  const tipId = React.useId();
  const [open, setOpen] = React.useState(false);
  const effectiveDisabled = disabled || !content || (typeof content === 'string' && !content.trim());

  React.useEffect(() => {
    if (effectiveDisabled && open) setOpen(false);
  }, [effectiveDisabled, open]);

  React.useEffect(() => {
    if (!open) return;
    const dismiss = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
    };
    document.addEventListener('keydown', dismiss, true);
    return () => document.removeEventListener('keydown', dismiss, true);
  }, [open]);

  if (effectiveDisabled) return children;

  return <Tooltip.Root open={open} onOpenChange={setOpen}>
    <Tooltip.Trigger render={children} aria-describedby={open ? tipId : undefined} delay={delay} />
    <Tooltip.Portal>
      <Tooltip.Positioner className="help-label-positioner" side={side} align={align} sideOffset={sideOffset} collisionPadding={12}>
        <Tooltip.Popup id={tipId} role="tooltip" className="help-label-popup">{content}</Tooltip.Popup>
      </Tooltip.Positioner>
    </Tooltip.Portal>
  </Tooltip.Root>;
}

/** Keeps secondary instructions on the label, available on hover and focus. */
export function HelpLabel({ children, help }: { children: React.ReactNode; help: string }): React.ReactElement {
  return <HoverTip content={help} side="top" align="start" sideOffset={8}>
    <span tabIndex={0} className="help-label">{children}</span>
  </HoverTip>;
}
