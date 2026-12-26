import { editionNavItems, type EditionPageId } from '@/edition';
import { storageKeys } from '../../../shared/edition';
import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import { Gauge, Box, Settings, LayoutDashboard, PanelLeft } from 'lucide-react';
import { cn } from '@/lib/utils';
import { HoverTip } from '@/components/ui/help-label';
import { MOTION_DUR, MOTION_EASE, prefersReducedMotion, useSlidingIndicator } from '@/lib/motion';
import { getApi } from '@/bridge/api';
import { showErrorToast } from '@/lib/toast';
import type { XwXDeckUpdateState } from '@/bridge/types';

export type PageId = EditionPageId | 'signal' | 'models' | 'settings';

const RAIL_RING_RADIUS = 5.9;
const RAIL_RING_CIRCUMFERENCE = 2 * Math.PI * RAIL_RING_RADIUS;

function RailUpdateAvailableIcon(): React.ReactElement {
  return (
    <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <circle cx="8" cy="8" r="6.1" />
      <path d="M8 10.75V5.65" />
      <path d="M5.75 7.75 8 5.5 10.25 7.75" />
    </svg>
  );
}

function RailUpdateProgressRing({ percent }: { percent: number }): React.ReactElement {
  const clamped = Math.max(5, Math.min(100, percent));
  const offset = RAIL_RING_CIRCUMFERENCE * (1 - clamped / 100);
  return (
    <svg width="15" height="15" viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <circle cx="8" cy="8" r={RAIL_RING_RADIUS} stroke="currentColor" strokeOpacity="0.22" strokeWidth="1.9" />
      <circle
        cx="8"
        cy="8"
        r={RAIL_RING_RADIUS}
        stroke="currentColor"
        strokeWidth="1.9"
        strokeLinecap="round"
        strokeDasharray={RAIL_RING_CIRCUMFERENCE.toFixed(2)}
        strokeDashoffset={offset.toFixed(2)}
        transform="rotate(-90 8 8)"
      />
    </svg>
  );
}

function RailUpdateReadyIcon(): React.ReactElement {
  return (
    <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M13.5 8a5.5 5.5 0 1 1-1.45-3.72" />
      <path d="M13.5 2.85v2.8h-2.8" />
    </svg>
  );
}

interface Props {
  readonly activePage: PageId;
  readonly onNavigate: (page: PageId) => void;
  readonly updateState: XwXDeckUpdateState | null;
}

const NAV_ITEMS: Array<{ id: PageId; label: string; tip: string; Icon: React.ElementType }> = [
  { id: 'signal',   label: 'Trace', tip: 'Trace', Icon: Gauge },
  { id: 'models',   label: '模型',      tip: '模型',      Icon: Box },
  ...editionNavItems,
];

export function Rail({ activePage, onNavigate, updateState }: Props): React.ReactElement {
  useLanguage();
  const api = getApi();
  const hasUpdateCue = updateState?.updateAvailable === true;
  const isDownloading = updateState?.status === 'downloading';
  const downloadPercent = Math.round(updateState?.percent || 0);
  const updateTip = isDownloading
    ? t("设置，正在下载 XwX Deck {0}，{1}%", updateState?.targetVersion || '', downloadPercent)
    : updateState?.status === 'ready'
      ? updateState.installMode === 'manual-dmg'
        ? t("设置，XwX Deck {0} 已下载，点击打开安装包", updateState.targetVersion || '')
        : t("设置，XwX Deck {0} 已准备好，点击重启更新", updateState.targetVersion || '')
      : hasUpdateCue
        ? t("设置，发现新版本 {0}", updateState?.targetVersion || '')
        : t('设置');
  const navRef = React.useRef<HTMLElement>(null);
  const pillRef = React.useRef<HTMLSpanElement>(null);
  const [collapsed, setCollapsed] = React.useState<boolean>(() => {
    try { return localStorage.getItem(storageKeys.sidebar) === 'collapsed'; } catch { return false; }
  });

  useSlidingIndicator(navRef, pillRef, '.rail-btn[aria-current="page"]', activePage, {
    axis: 'y',
    deps: [collapsed],
  });

  const toggleCollapsed = React.useCallback(() => {
    const content = document.querySelector<HTMLElement>('.content-column');
    const beforeLeft = content?.getBoundingClientRect().left;
    setCollapsed(prev => {
      const next = !prev;
      try { localStorage.setItem(storageKeys.sidebar, next ? 'collapsed' : 'expanded'); } catch { /* ignore */ }
      document.body.dataset.sidebar = next ? 'collapsed' : '';
      if (content && beforeLeft !== undefined && !prefersReducedMotion() && typeof content.animate === 'function') {
        const afterLeft = content.getBoundingClientRect().left;
        const dx = beforeLeft - afterLeft;
        if (Math.abs(dx) > 0.5) {
          const prevShadow = content.style.boxShadow;
          if (dx < 0) content.style.boxShadow = `${Math.ceil(Math.abs(dx)) + 24}px 0 0 0 var(--paper)`;
          const anim = content.animate(
            [{ transform: `translate3d(${dx}px, 0, 0)` }, { transform: 'translate3d(0, 0, 0)' }],
            { duration: MOTION_DUR.panel, easing: MOTION_EASE },
          );
          const clear = () => { content.style.boxShadow = prevShadow; };
          anim.addEventListener?.('finish', clear, { once: true });
          anim.addEventListener?.('cancel', clear, { once: true });
        }
      }
      return next;
    });
  }, []);

  React.useEffect(() => {
    document.body.dataset.sidebar = collapsed ? 'collapsed' : '';
  }, [collapsed]);

  return (
    <nav ref={navRef} className="rail" aria-label={t("主要功能")}>
      <span ref={pillRef} className="rail-pill" aria-hidden="true" />
      <HoverTip content={collapsed ? t('展开侧栏') : t('收起侧栏')} side="right" disabled={!collapsed}>
        <button
          type="button"
          className="rail-btn rail-toggle"
          id="railToggle"
          data-tip={collapsed ? t('展开侧栏') : t('收起侧栏')}
          aria-label={collapsed ? t('展开侧栏') : t('收起侧栏')}
          onClick={toggleCollapsed}
        >
          <PanelLeft size={20} />
          <span className="rail-label">{t("收起侧栏")}</span>
        </button>
      </HoverTip>

      {NAV_ITEMS.map(({ id, label, tip, Icon }) => (
        <HoverTip key={id} content={t(tip)} side="right" disabled={!collapsed}>
          <button
            type="button"
            className={cn('rail-btn', activePage === id && 'current')}
            data-page={id}
            data-tip={t(tip)}
            aria-current={activePage === id ? 'page' : undefined}
            aria-label={t(label)}
            onClick={() => onNavigate(id)}
          >
            <Icon size={20} />
            <span className="rail-label">{t(label)}</span>
          </button>
        </HoverTip>
      ))}

      <span className="rail-spring" />

      <HoverTip content={t("仪表盘")} side="right" disabled={!collapsed}>
        <button
          type="button"
          className="rail-btn"
          id="dashBtn"
          data-tip={t("仪表盘")}
          aria-label={t("仪表盘")}
          onClick={() => void api.openDashboard().catch(error => showErrorToast(t('打开仪表盘失败'), error))}
        >
          <LayoutDashboard size={20} />
          <span className="rail-label">{t("仪表盘")}</span>
        </button>
      </HoverTip>

      <HoverTip content={updateTip} side="right" disabled={!collapsed && !hasUpdateCue}>
        <button
          type="button"
          className="rail-btn"
          data-page="settings"
          data-update-status={hasUpdateCue ? updateState?.status : undefined}
          data-tip={updateTip}
          aria-current={activePage === 'settings' ? 'page' : undefined}
          aria-label={updateTip}
          onClick={() => onNavigate('settings')}
        >
          <Settings size={20} aria-hidden="true" />
          <span className="rail-label">{t("设置")}</span>
          {hasUpdateCue && (
            <span
              className={cn(
                'rail-update-status',
                isDownloading ? 'is-downloading' : updateState?.status === 'ready' ? 'is-ready' : 'is-available',
              )}
              id="settingsUpdateCue"
              aria-hidden="true"
            >
              {isDownloading ? (
                <RailUpdateProgressRing percent={downloadPercent} />
              ) : updateState?.status === 'ready' ? (
                <RailUpdateReadyIcon />
              ) : (
                <RailUpdateAvailableIcon />
              )}
            </span>
          )}
        </button>
      </HoverTip>
    </nav>
  );
}
