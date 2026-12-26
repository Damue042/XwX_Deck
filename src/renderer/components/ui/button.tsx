import * as React from 'react';
import { Button as ButtonPrimitive } from '@base-ui/react/button';
import { cn } from '@/lib/utils';

/** Shared text labels let CSS align the rendered glyphs, including plain-string children. */
export function Button({ variant = 'outline', size = 'default', reserveLabel, className, children, ...props }:
  Omit<ButtonPrimitive.Props, 'className'> & {
    variant?: 'default' | 'outline' | 'ghost' | 'danger' | 'danger-ghost';
    size?: 'default' | 'sm' | 'icon';
    /** Reserves horizontal width via CSS ::after so busy-label swaps never shift neighboring controls. */
    reserveLabel?: string;
    className?: string;
  }): React.ReactElement {
  return <ButtonPrimitive data-slot="button" data-reserve-label={reserveLabel || undefined} className={cn('btn', variant === 'default' && 'primary',
    (variant === 'ghost' || variant === 'danger-ghost') && 'control-ghost', variant === 'danger' && 'danger',
    variant === 'danger-ghost' && 'danger-ghost',
    size === 'icon' && 'control-icon', size === 'sm' && 'control-small', className)} {...props}>
    {React.Children.map(children, child => typeof child === 'number' || typeof child === 'string' && child.trim()
      ? <span data-slot="button-label">{child}</span> : child)}
  </ButtonPrimitive>;
}
