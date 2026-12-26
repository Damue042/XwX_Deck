import { Button } from '@/components/ui/button';
import * as React from 'react';
import { Menu } from '@base-ui/react/menu';
import { Ellipsis, LoaderCircle } from 'lucide-react';
import { t } from '@/lib/i18n';
import { showErrorToast } from '@/lib/toast';
import { useConfirm, type ConfirmOptions } from './confirm-dialog';

export interface ConfigurationDeleteProps {
  confirmation: ConfirmOptions;
  onDelete: () => Promise<void>;
  beforeConfirm?: () => boolean | Promise<boolean>;
  label?: string;
  busyLabel?: string;
  disabled?: boolean;
  id?: string;
  menuLabel?: string;
}

function useConfigurationDelete({ confirmation, onDelete, beforeConfirm, disabled, returnFocus }: {
  confirmation: ConfirmOptions;
  onDelete: () => Promise<void>;
  beforeConfirm?: () => boolean | Promise<boolean>;
  disabled?: boolean;
  returnFocus?: React.RefObject<HTMLElement | null>;
}) {
  const confirm = useConfirm();
  const pending = React.useRef(false);
  const [busy, setBusy] = React.useState(false);
  const remove = async () => {
    if (disabled || pending.current) return;
    pending.current = true;
    try {
      if (beforeConfirm && !await beforeConfirm()) return;
      if (!await confirm({ ...confirmation, returnFocus, confirmText: confirmation.confirmText ?? t('删除'), tone: 'danger' })) return;
      setBusy(true);
      await onDelete();
    } catch (error) { showErrorToast(t('删除配置失败'), error); }
    finally { pending.current = false; setBusy(false); }
  };
  return { busy, remove };
}

/** One deletion control and confirmation flow for saved configurations. */
export function ConfigurationDeleteAction({ confirmation, onDelete, beforeConfirm, disabled, id, label, busyLabel }: ConfigurationDeleteProps): React.ReactElement {
  const trigger = React.useRef<HTMLButtonElement>(null);
  const { busy, remove } = useConfigurationDelete({ confirmation, onDelete, beforeConfirm, disabled, returnFocus: trigger });
  const text = label ?? t('删除配置');
  const busyText = busyLabel ?? t('删除中…');
  return <Button variant="danger-ghost" size="sm" ref={trigger} id={id} type="button" className="provider-text-action configuration-destructive"
    reserveLabel={busyText} disabled={disabled || busy} aria-busy={busy} onClick={() => void remove()}>
    {busy ? busyText : text}
  </Button>;
}

/** Destructive menu item reusing the shared confirmation and error toast flow inside an existing Menu.Popup. */
export function ConfigurationDeleteMenuItem({ confirmation, onDelete, beforeConfirm, disabled, id, label, busyLabel, returnFocus }: ConfigurationDeleteProps & {
  returnFocus?: React.RefObject<HTMLElement | null>;
}): React.ReactElement {
  const { busy, remove } = useConfigurationDelete({ confirmation, onDelete, beforeConfirm, disabled, returnFocus });
  return <Menu.Item id={id} className="conversation-header-menu-item configuration-destructive" data-danger="true"
    disabled={disabled || busy} closeOnClick onClick={() => void remove()}>
    {busy ? busyLabel ?? t('删除中…') : label ?? t('删除配置')}
  </Menu.Item>;
}

/** Header overflow menu hosting configuration removal cleanly away from save bars. */
export function ConfigurationDeleteMenu({ confirmation, onDelete, beforeConfirm, disabled, id, label, busyLabel, menuLabel }: ConfigurationDeleteProps): React.ReactElement {
  const trigger = React.useRef<HTMLButtonElement>(null);
  const { busy, remove } = useConfigurationDelete({ confirmation, onDelete, beforeConfirm, disabled, returnFocus: trigger });
  return <Menu.Root>
    <Menu.Trigger ref={trigger} type="button" className="provider-menu-trigger configuration-delete-trigger"
      aria-label={menuLabel ?? t('更多操作')} disabled={disabled || busy} aria-busy={busy || undefined}>
      {busy ? <LoaderCircle size={16} className="spinner" aria-hidden="true" /> : <Ellipsis size={16} aria-hidden="true" />}
    </Menu.Trigger>
    <Menu.Portal>
      <Menu.Positioner className="conversation-header-menu-positioner" side="bottom" align="end" sideOffset={4}>
        <Menu.Popup className="conversation-header-menu provider-menu">
          <Menu.Item id={id} className="conversation-header-menu-item configuration-destructive" data-danger="true"
            disabled={disabled || busy} closeOnClick onClick={() => void remove()}>
            {busy ? busyLabel ?? t('删除中…') : label ?? t('删除配置')}
          </Menu.Item>
        </Menu.Popup>
      </Menu.Positioner>
    </Menu.Portal>
  </Menu.Root>;
}
