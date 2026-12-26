import * as React from 'react';
import { SidePanel } from '@/components/ui/side-panel';
import { Button } from '@/components/ui/button';
import type { XwXDeckUpdateState } from '@/bridge/types';
import { t, useLanguage } from '@/lib/i18n';
import { useScrollFadeRef } from '@/lib/usePageScroll';
import {
  BUNDLED_RELEASE_NOTES,
  OPEN_RELEASE_NOTES_EVENT,
  compareSemver,
  formatReleaseDate,
  isValidSemver,
  normalizeVersion,
  parseReleaseNoteItems,
  type ReleaseNoteEntry,
} from '../../../shared/releaseNotes';

export { OPEN_RELEASE_NOTES_EVENT };

export interface ReleaseNotesSheetProps {
  readonly updateState: XwXDeckUpdateState | null;
  readonly onPrimaryAction?: () => void | Promise<void>;
  readonly open?: boolean;
  readonly onOpenChange?: (open: boolean) => void;
  readonly finalFocus?: React.ComponentProps<typeof SidePanel>['finalFocus'];
}

interface DisplayReleaseEntry extends ReleaseNoteEntry {
  readonly statusKind?: 'ready' | 'available' | 'downloading' | 'current';
}

export function ReleaseNotesSheet({
  updateState,
  onPrimaryAction,
  open: controlledOpen,
  onOpenChange,
  finalFocus,
}: ReleaseNotesSheetProps): React.ReactElement {
  useLanguage();
  const [internalOpen, setInternalOpen] = React.useState(false);
  const isControlled = controlledOpen !== undefined;
  const open = isControlled ? controlledOpen : internalOpen;

  const setOpen = React.useCallback((next: boolean) => {
    if (!isControlled) setInternalOpen(next);
    onOpenChange?.(next);
  }, [isControlled, onOpenChange]);

  const scrollNodeRef = React.useRef<HTMLDivElement | null>(null);
  const scrollFadeRef = useScrollFadeRef('y');
  const setScrollRef = React.useCallback((node: HTMLDivElement | null) => {
    scrollNodeRef.current = node;
    scrollFadeRef(node);
  }, [scrollFadeRef]);

  React.useEffect(() => {
    const handleOpen = () => setOpen(true);
    window.addEventListener(OPEN_RELEASE_NOTES_EVENT, handleOpen);
    return () => window.removeEventListener(OPEN_RELEASE_NOTES_EVENT, handleOpen);
  }, [setOpen]);

  React.useLayoutEffect(() => {
    if (open && scrollNodeRef.current) {
      scrollNodeRef.current.scrollTop = 0;
    }
  }, [open]);

  const currentVersion = normalizeVersion(updateState?.currentVersion);
  const targetVersion = normalizeVersion(updateState?.targetVersion);
  const hasPendingUpdate = updateState?.updateAvailable === true
    && Boolean(targetVersion)
    && targetVersion !== currentVersion;
  const updateStatus = updateState?.status;
  const isReady = hasPendingUpdate && (updateStatus === 'ready' || updateStatus === 'installing');
  const isDownloading = hasPendingUpdate && updateStatus === 'downloading';
  const isInstalling = hasPendingUpdate && updateStatus === 'installing';
  const manualMacUpdate = updateState?.installMode === 'manual-dmg';

  const entries = React.useMemo<readonly DisplayReleaseEntry[]>(() => {
    const result: DisplayReleaseEntry[] = [];

    if (hasPendingUpdate && targetVersion) {
      const manifestItems = parseReleaseNoteItems(updateState?.releaseNotes);
      const bundledMatch = BUNDLED_RELEASE_NOTES.find(item => item.version === targetVersion);
      const items = manifestItems.length > 0 ? manifestItems : (bundledMatch?.items ?? []);
      const date = formatReleaseDate(updateState?.releaseDate) ?? bundledMatch?.date;
      result.push({
        version: targetVersion,
        date,
        items,
        statusKind: isReady ? 'ready' : isDownloading ? 'downloading' : 'available',
      });
    }

    const installed: DisplayReleaseEntry[] = BUNDLED_RELEASE_NOTES
      .filter(item => !hasPendingUpdate || item.version !== targetVersion)
      .map(item => ({
        ...item,
        ...(currentVersion && item.version === currentVersion
          ? { statusKind: 'current' as const }
          : {}),
      }));

    if (
      currentVersion
      && isValidSemver(currentVersion)
      && (!hasPendingUpdate || currentVersion !== targetVersion)
      && !installed.some(item => item.version === currentVersion)
    ) {
      const currentEntry: DisplayReleaseEntry = {
        version: currentVersion,
        items: [],
        statusKind: 'current',
      };
      const insertAt = installed.findIndex(item => compareSemver(currentVersion, item.version) > 0);
      if (insertAt === -1) installed.push(currentEntry);
      else installed.splice(insertAt, 0, currentEntry);
    }

    return [...result, ...installed];
  }, [
    currentVersion,
    hasPendingUpdate,
    isDownloading,
    isReady,
    targetVersion,
    updateState?.releaseDate,
    updateState?.releaseNotes,
  ]);

  const showFooter = hasPendingUpdate && Boolean(onPrimaryAction);
  const primaryDisabled = isDownloading || isInstalling;
  const primaryLabel = isInstalling
    ? t('处理中…')
    : isDownloading
      ? t('下载中')
      : isReady
        ? (manualMacUpdate ? t('打开安装') : t('重启至 {0}', targetVersion))
        : t('立即下载');

  const handlePrimaryClick = () => {
    if (primaryDisabled || !onPrimaryAction) return;
    setOpen(false);
    void onPrimaryAction();
  };

  return (
    <SidePanel
      open={open}
      onOpenChange={setOpen}
      id="releaseNotesSheet"
      closeId="releaseNotesClose"
      title={t('更新说明')}
      closeLabel={t('关闭更新说明')}
      finalFocus={finalFocus}
      bodyClassName="rn-sheet-body"
    >
      <div
        ref={setScrollRef}
        className={`rn-sheet-scroll${showFooter ? ' has-footer' : ''}`}
      >
        <div className="rn-list">
          {entries.map((entry, index) => {
            const isPendingEntry = entry.statusKind === 'ready'
              || entry.statusKind === 'available'
              || entry.statusKind === 'downloading';
            const statusLabel = entry.statusKind === 'ready'
              ? t('已就绪')
              : entry.statusKind === 'downloading'
                ? t('下载中')
                : entry.statusKind === 'available'
                  ? t('可更新')
                  : entry.statusKind === 'current'
                    ? t('当前')
                    : undefined;
            return (
              <article
                className="rn-entry"
                key={entry.version}
                data-primary={index === 0 ? 'true' : undefined}
                data-ready={isPendingEntry && entry.statusKind !== 'downloading' ? 'true' : undefined}
              >
                <div className="rn-entry-head">
                  <div className="rn-ver-wrap">
                    <span className="rn-ver mono">{entry.version}</span>
                    {statusLabel && (
                      <span
                        className={`rn-status${
                          entry.statusKind === 'ready' || entry.statusKind === 'available'
                            ? ' is-ready'
                            : entry.statusKind === 'downloading'
                              ? ' is-downloading'
                              : ''
                        }`}
                      >
                        {statusLabel}
                      </span>
                    )}
                  </div>
                  {entry.date && (
                    <time className="rn-date mono" dateTime={entry.date}>
                      {entry.date}
                    </time>
                  )}
                </div>
                {entry.items.length > 0 ? (
                  <ul className="rn-bullets">
                    {entry.items.map((line, itemIndex) => (
                      <li key={itemIndex}>{line}</li>
                    ))}
                  </ul>
                ) : (
                  <p className="rn-empty">{t('暂无更新说明')}</p>
                )}
              </article>
            );
          })}
        </div>
      </div>
      {showFooter && (
        <footer className="rn-sheet-footer">
          <Button
            type="button"
            variant="outline"
            onClick={() => setOpen(false)}
          >
            {t('稍后')}
          </Button>
          <Button
            type="button"
            variant="default"
            disabled={primaryDisabled}
            aria-busy={primaryDisabled || undefined}
            onClick={handlePrimaryClick}
          >
            {primaryLabel}
          </Button>
        </footer>
      )}
    </SidePanel>
  );
}
