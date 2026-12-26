import * as React from 'react';
import { useBridge } from '@/bridge/store';
import type { XwXDeckUpdateState } from '@/bridge/types';
import { t } from '@/lib/i18n';
import { closeToast, hasToast, showToast } from '@/lib/toast';
import { updateFailureDescription } from '../../../shared/updateFeedback';
import {
  OPEN_RELEASE_NOTES_EVENT,
  isHigherSemver,
  isValidSemver,
  normalizeVersion,
  parseReleaseNoteItems,
} from '../../../shared/releaseNotes';

export const LAST_SEEN_APP_VERSION_KEY = 'xwxdeck.lastSeenAppVersion';
const MAX_RELEASE_NOTE_LINES = 5;
const MAX_RELEASE_NOTE_LENGTH = 280;

export function announceAvailableUpdate(
  update: XwXDeckUpdateState,
  download: () => Promise<XwXDeckUpdateState>,
  onUpdated: (next: XwXDeckUpdateState) => void,
  restart?: () => Promise<XwXDeckUpdateState>
): void {
  const version = update.targetVersion;
  if (!version || !update.updateAvailable) return;
  if (update.status !== 'available' && update.status !== 'downloading' && update.status !== 'ready') return;
  const id = `xwx-deck-update-${version}`;
  const manualMac = update.installMode === 'manual-dmg';
  const title = update.status === 'ready'
    ? t('XwX Deck {0} 已准备好', version)
    : t('XwX Deck {0} 可更新', version);
  const actionProps: React.ComponentPropsWithoutRef<'button'> = update.status === 'downloading'
    ? {
        type: 'button',
        disabled: true,
        children: t('下载中'),
        'aria-label': t('正在下载 {0}，{1}%', version, Math.round(update.percent || 0)),
      }
    : update.status === 'ready'
      ? {
          type: 'button',
          children: manualMac ? t('打开安装包') : t('重启更新'),
          'aria-label': manualMac ? t('打开安装包') : t('重启更新'),
          onClick: () => {
            closeToast(id);
            if (!restart) return;
            void restart()
              .then(next => {
                onUpdated(next);
                if (manualMac) {
                  showToast(t('安装包已打开，正在安全退出；退出后拖入“应用程序”替换'), 'info');
                }
              })
              .catch(error => showToast(manualMac ? t('打开安装包失败') : t('重启并完成更新失败'), 'error', undefined, {
                description: updateFailureDescription(error),
                timeout: 12_000,
              }));
          },
        }
      : {
          type: 'button',
          children: t('立即下载'),
          'aria-label': t('下载 XwX Deck {0}', version),
          onClick: () => {
            // Keep the release-notes toast visible on its normal reading timer; morph
            // the action in place instead of dismissing as soon as download starts.
            announceAvailableUpdate(
              { ...update, status: 'downloading', percent: update.percent ?? 0 },
              download,
              onUpdated,
              restart,
            );
            void download()
              .then(next => {
                onUpdated(next);
                if (next.status === 'error') {
                  closeToast(id);
                  showToast(t('更新下载失败'), 'error', undefined, {
                    description: updateFailureDescription(next.error),
                    timeout: 12_000,
                  });
                }
              })
              .catch(error => {
                closeToast(id);
                showToast(t('更新下载失败'), 'error', undefined, {
                  description: updateFailureDescription(error),
                  timeout: 12_000,
                });
              });
          },
        };

  showToast(title, 'info', id, {
    description: conciseReleaseNotes(update.releaseNotes),
    timeout: 5_000,
    actionProps,
  });
}

export function UpdateNotification(): null {
  const bridge = useBridge();
  const notifiedSignature = React.useRef('');
  const wasDownloading = React.useRef(false);
  const checkedAppVersion = React.useRef('');
  const update = bridge.updateState;
  const runtimeReady = bridge.runtime !== null;

  const automaticUpdates = bridge.runtime?.automaticUpdates;

  React.useEffect(() => {
    const currentVersion = normalizeVersion(update?.currentVersion);
    if (!runtimeReady || !isValidSemver(currentVersion)) return;
    if (checkedAppVersion.current === currentVersion) return;
    checkedAppVersion.current = currentVersion;

    let previousVersion: string | null = null;
    try {
      previousVersion = window.localStorage.getItem(LAST_SEEN_APP_VERSION_KEY);
    } catch {
      return;
    }

    const normalizedPrevious = normalizeVersion(previousVersion ?? undefined);
    try {
      if (normalizedPrevious !== currentVersion) {
        window.localStorage.setItem(LAST_SEEN_APP_VERSION_KEY, currentVersion);
      }
    } catch {
      return;
    }

    // First launch (no valid prior version) or downgrade/same version stays silent.
    if (!normalizedPrevious || !isValidSemver(normalizedPrevious)) return;
    if (!isHigherSemver(currentVersion, normalizedPrevious)) return;

    const id = `xwx-deck-updated-${currentVersion}`;
    showToast(t('已更新至 {0}', currentVersion), 'info', id, {
      timeout: 9_000,
      actionProps: {
        type: 'button',
        children: t('查看说明'),
        onClick: () => {
          closeToast(id);
          window.dispatchEvent(new CustomEvent('xwxdeck:navigate', { detail: 'settings' }));
          window.dispatchEvent(new Event(OPEN_RELEASE_NOTES_EVENT));
        },
      },
    });
  }, [runtimeReady, update?.currentVersion]);

  React.useEffect(() => {
    const version = update?.targetVersion;
    if (automaticUpdates !== false || !version || !update.updateAvailable || update.status !== 'available') return;

    const description = conciseReleaseNotes(update.releaseNotes);
    const signature = `${version}\u0000${description}`;
    if (notifiedSignature.current === signature) return;
    notifiedSignature.current = signature;

    announceAvailableUpdate(
      update,
      () => bridge.api.downloadUpdate(),
      next => bridge.patch({ updateState: next }),
      () => bridge.api.restartAndInstall(),
    );
  }, [automaticUpdates, bridge.api, bridge.patch, update?.releaseNotes, update?.status, update?.targetVersion, update?.updateAvailable]);

  React.useEffect(() => {
    const version = update?.targetVersion;
    if (!version || update.status === 'available') return;
    const id = `xwx-deck-update-${version}`;
    if (update.updateAvailable && (update.status === 'downloading' || update.status === 'ready')) {
      // Never cut short an already-visible release-notes toast when a fast download
      // starts or finishes; update its title and action in place and let its normal
      // timeout (paused on hover) handle dismissal.
      if (hasToast(id)) {
        announceAvailableUpdate(
          update,
          () => bridge.api.downloadUpdate(),
          next => bridge.patch({ updateState: next }),
          () => bridge.api.restartAndInstall(),
        );
      }
      return;
    }
    if (hasToast(id)) closeToast(id);
  }, [bridge.api, bridge.patch, update?.installMode, update?.releaseNotes, update?.status, update?.targetVersion, update?.updateAvailable]);

  React.useEffect(() => {
    if (update?.status === 'downloading' && !update.background) {
      wasDownloading.current = true;
      return;
    }
    if (wasDownloading.current && update?.status === 'error') {
      wasDownloading.current = false;
      showToast(t('更新下载失败'), 'error', undefined, {
        description: updateFailureDescription(update.error),
        timeout: 12_000
      });
    } else if (update?.status !== 'downloading') {
      wasDownloading.current = false;
    }
  }, [update?.background, update?.error, update?.status]);

  return null;
}

function conciseReleaseNotes(value: string | undefined): string {
  const fallback = t('下载完成后重启即可更新。');
  const lines = parseReleaseNoteItems(value).slice(0, MAX_RELEASE_NOTE_LINES);
  const text = lines.join('\n');
  if (!text) return fallback;
  return text.length > MAX_RELEASE_NOTE_LENGTH
    ? `${text.slice(0, MAX_RELEASE_NOTE_LENGTH - 1).trimEnd()}…`
    : text;
}
