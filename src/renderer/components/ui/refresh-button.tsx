import type * as React from 'react';
import { RefreshCw } from 'lucide-react';
import { Button } from './button';
import { HoverTip } from './help-label';

/** Shared busy/disabled feedback for icon-only refresh actions. */
export function RefreshButton({ busy, label, size = 16, disabled, className = 'configuration-close', title, ...props }: Omit<React.ComponentProps<'button'>, 'children' | 'aria-busy'> & {
  busy: boolean;
  label: string;
  size?: number;
}): React.ReactElement {
  return <HoverTip content={title ?? label} disabled={disabled || busy}>
    <Button {...props} type="button" variant="ghost" size="icon" className={className} aria-label={label} aria-busy={busy} disabled={disabled || busy}>
      <RefreshCw size={size} className={busy ? 'configuration-refresh-spinner' : undefined} aria-hidden="true" />
    </Button>
  </HoverTip>;
}
