import * as React from 'react';
import { createPortal } from 'react-dom';
import { Dialog } from '@base-ui/react/dialog';
import { Menu } from '@base-ui/react/menu';
import { Popover } from '@base-ui/react/popover';
import {
  Bell,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronUp,
  Copy,
  Ellipsis,
  ExternalLink,
  Loader2,
  RotateCw,
  Settings2,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import { ChoiceSelect, type ChoiceItem } from '@/components/ui/choice-select';
import { useConfirm } from '@/components/ui/confirm-dialog';
import { HoverTip } from '@/components/ui/help-label';
import { Input } from '@/components/ui/input';
import { SearchInput } from '@/components/ui/search-input';
import { SecretInput } from '@/components/ui/secret-input';
import { SidePanel } from '@/components/ui/side-panel';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsList, TabsTab } from '@/components/ui/tabs';
import { useBridge } from '@/bridge/store';
import { showToast } from '@/lib/toast';
import { useSlidingIndicator } from '@/lib/motion';
import { normalizeErrorMessage } from '../../../shared/errors';
import { useScrollFadeRef } from '@/lib/usePageScroll';
import { CountryFlag, ServiceIcon } from './HeroSmsIcons';
import {
  ALL_COUNTRY_BY_ID,
  buildCuratedServices,
  filterAndRankServices,
  formatCountryName,
  formatOperatorName,
  formatServiceName,
  isCuratedCountry,
  matchesCountryQuery,
} from './heroSmsCatalog';
import type {
  HeroSmsActivationOrder,
  HeroSmsActivationPrice,
  HeroSmsCatalog,
  HeroSmsConfig,
  HeroSmsHistoryRecord,
  HeroSmsOperatorOffer,
  HeroSmsPollResult,
  HeroSmsPriceTier,
  HeroSmsRentCatalog,
  HeroSmsRentOrder,
  HeroSmsRentStatus,
  HeroSmsService,
} from '../types';

type TabId = 'activation' | 'rent' | 'history';
type CountrySort =
  | 'recommended'
  | 'rate-desc'
  | 'popular'
  | 'price-asc'
  | 'price-desc'
  | 'retail-asc'
  | 'retail-desc'
  | 'count-desc'
  | 'count-asc'
  | 'name-asc';
type VerificationMode = '0' | '1' | '2';

export type HeroSmsCall = (action: string, data?: Record<string, unknown>) => Promise<unknown>;

interface Props {
  readonly active: boolean;
  readonly expanded: boolean;
  readonly setExpanded: (open: boolean) => void;
}

export interface HeroSmsNotifyPrefs {
  readonly desktopNotify: boolean;
  readonly autoCopy: boolean;
}

export interface HeroSmsToolViewProps extends Props {
  readonly heroSmsCall: HeroSmsCall;
  readonly copyText?: (value: string) => Promise<void>;
  readonly standalone?: boolean;
  readonly headerActions?: React.ReactNode;
  readonly hideNotifyTrigger?: boolean;
  readonly notifyPrefs?: HeroSmsNotifyPrefs;
  readonly onToggleDesktopNotify?: (enabled: boolean) => void;
  readonly onToggleAutoCopy?: (enabled: boolean) => void;
}

const HEROSMS_NOTIFY_PREFS_KEY = 'xwxdeck.herosmsNotifyPrefs';
const CODE_COPIED_FLASH_MS = 1400;

const DEFAULT_NOTIFY_PREFS: HeroSmsNotifyPrefs = {
  desktopNotify: true,
  autoCopy: false,
};

export function loadHeroSmsNotifyPrefs(): HeroSmsNotifyPrefs {
  try {
    const raw = localStorage.getItem(HEROSMS_NOTIFY_PREFS_KEY);
    if (!raw) return DEFAULT_NOTIFY_PREFS;
    const parsed = JSON.parse(raw) as Partial<HeroSmsNotifyPrefs> | null;
    return {
      desktopNotify: typeof parsed?.desktopNotify === 'boolean' ? parsed.desktopNotify : true,
      autoCopy: typeof parsed?.autoCopy === 'boolean' ? parsed.autoCopy : false,
    };
  } catch {
    return DEFAULT_NOTIFY_PREFS;
  }
}

export function saveHeroSmsNotifyPrefs(prefs: HeroSmsNotifyPrefs): void {
  try {
    localStorage.setItem(HEROSMS_NOTIFY_PREFS_KEY, JSON.stringify(prefs));
  } catch {
    // Ignore storage quota or sandbox errors.
  }
}

async function copyTextWithFallback(
  value: string,
  nativeCopy?: (value: string) => Promise<void>,
): Promise<boolean> {
  if (typeof nativeCopy === 'function') {
    try {
      await nativeCopy(value);
      return true;
    } catch {
      // Fall back to Web Clipboard API below.
    }
  }
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(value);
      return true;
    } catch {
      // HTTP 内网地址等非安全上下文下 Clipboard API 可能被拒，降级到选区复制。
    }
  }
  if (typeof document === 'undefined' || !document.body) return false;
  const textarea = document.createElement('textarea');
  textarea.value = value;
  textarea.setAttribute('readonly', '');
  textarea.style.position = 'fixed';
  textarea.style.top = '-9999px';
  textarea.style.left = '-9999px';
  textarea.style.opacity = '0';
  document.body.appendChild(textarea);
  textarea.focus();
  textarea.select();
  textarea.setSelectionRange(0, value.length);
  let ok = false;
  try {
    ok = document.execCommand('copy');
  } catch {
    ok = false;
  } finally {
    document.body.removeChild(textarea);
  }
  return ok;
}

const COUNTRY_SORTS: readonly ChoiceItem[] = [
  { id: 'recommended', label: '默认推荐' },
  { id: 'rate-desc', label: '到达率优先' },
  { id: 'popular', label: '热门优先' },
  { id: 'price-asc', label: '价格从低到高' },
  { id: 'price-desc', label: '价格从高到低' },
  { id: 'retail-asc', label: '零售价从低到高' },
  { id: 'retail-desc', label: '零售价从高到低' },
  { id: 'count-desc', label: '可用数量从多到少' },
  { id: 'count-asc', label: '可用数量从少到多' },
  { id: 'name-asc', label: '按国家名称' },
];

const VERIFICATION_MODES: readonly { id: VerificationMode; label: string }[] = [
  { id: '0', label: '短信' },
  { id: '1', label: 'FlashCall + 短信' },
  { id: '2', label: '语音' },
];

const RENT_DURATIONS: readonly ChoiceItem[] = [
  { id: '24', label: '24 小时' },
  { id: '72', label: '3 天' },
  { id: '168', label: '7 天' },
  { id: '336', label: '14 天' },
  { id: '720', label: '30 天' },
];

const EXTEND_DURATIONS = RENT_DURATIONS;
const ZH_CN_COLLATOR = new Intl.Collator('zh-CN');

const TWO_DIGIT_ITU_CODES = new Set([
  '20', '27', '30', '31', '32', '33', '34', '36', '39', '40', '41', '43', '44', '45', '46', '47', '48', '49',
  '51', '52', '53', '54', '55', '56', '57', '58', '60', '61', '62', '63', '64', '65', '66',
  '81', '82', '84', '86', '90', '91', '92', '93', '94', '95', '98',
]);

function groupSubscriberDigits(local: string): string {
  if (local.length <= 4) return local;
  if (local.length === 8) return `${local.slice(0, 4)} ${local.slice(4)}`;
  if (local.length === 9) return `${local.slice(0, 3)} ${local.slice(3, 6)} ${local.slice(6)}`;
  if (local.length === 10) return `${local.slice(0, 3)} ${local.slice(3, 6)} ${local.slice(6)}`;
  if (local.length === 11) return `${local.slice(0, 3)} ${local.slice(3, 7)} ${local.slice(7)}`;
  const chunks: string[] = [];
  let i = 0;
  while (i < local.length) {
    const rem = local.length - i;
    const step = rem === 4 ? 4 : rem > 4 ? 3 : rem;
    chunks.push(local.slice(i, i + step));
    i += step;
  }
  return chunks.join(' ');
}

interface FormattedPhone {
  readonly display: string;
  readonly copy: string;
  readonly dial: string;
  readonly local: string;
  readonly localDisplay: string;
}

function formatPhone(rawPhone: string | null | undefined, countryId?: number | null): FormattedPhone {
  const raw = String(rawPhone ?? '').trim();
  const digits = raw.replace(/\D/gu, '');
  if (!digits) return { display: raw || '—', copy: raw, dial: '', local: raw, localDisplay: raw || '—' };

  const knownDial = countryId !== null && countryId !== undefined
    ? ALL_COUNTRY_BY_ID[countryId]?.dial
    : undefined;
  let dial = '';
  let rest = digits;

  if (knownDial && digits.startsWith(knownDial) && digits.length > knownDial.length + 4) {
    dial = knownDial;
    rest = digits.slice(knownDial.length);
  } else if (knownDial === '1' && digits.length === 10) {
    dial = '1';
    rest = digits;
  } else if (digits.startsWith('1') && digits.length === 11) {
    dial = '1';
    rest = digits.slice(1);
  } else if (digits.startsWith('7') && digits.length === 11) {
    dial = '7';
    rest = digits.slice(1);
  } else if (digits.length >= 9 && TWO_DIGIT_ITU_CODES.has(digits.slice(0, 2))) {
    dial = digits.slice(0, 2);
    rest = digits.slice(2);
  } else if (digits.length >= 10) {
    dial = digits.slice(0, 3);
    rest = digits.slice(3);
  }

  if (!dial) return { display: digits, copy: digits, dial: '', local: digits, localDisplay: digits };

  const copy = `+${dial}${rest}`;
  let localDisplay: string;
  if (dial === '1' && rest.length === 10) {
    localDisplay = `(${rest.slice(0, 3)}) ${rest.slice(3, 6)}-${rest.slice(6)}`;
  } else if (dial === '7' && rest.length === 10) {
    localDisplay = `(${rest.slice(0, 3)}) ${rest.slice(3, 6)}-${rest.slice(6, 8)}-${rest.slice(8)}`;
  } else if (dial === '44' && rest.length === 10) {
    localDisplay = `${rest.slice(0, 4)} ${rest.slice(4)}`;
  } else if (dial === '86' && rest.length === 11) {
    localDisplay = `${rest.slice(0, 3)} ${rest.slice(3, 7)} ${rest.slice(7)}`;
  } else {
    localDisplay = groupSubscriberDigits(rest);
  }
  return {
    display: `+${dial} ${localDisplay}`,
    copy,
    dial,
    local: rest,
    localDisplay,
  };
}

function getRetryCooldownRemainingSec(order: HeroSmsActivationOrder, nowMs: number): number {
  const parseTs = (raw: string | null | undefined): number => {
    if (!raw) return NaN;
    const normalized = raw.includes('T') ? raw : raw.replace(' ', 'T');
    return Date.parse(normalized);
  };
  const createdMs = parseTs(order.createdAt);
  if (Number.isFinite(createdMs)) {
    const remainingMs = 120_000 - (nowMs - createdMs);
    return remainingMs > 0 ? Math.ceil(remainingMs / 1000) : 0;
  }
  const expiresMs = parseTs(order.expiresAt);
  if (Number.isFinite(expiresMs)) {
    const remainingMs = (expiresMs - nowMs) - 18 * 60_000;
    return remainingMs > 0 ? Math.ceil(remainingMs / 1000) : 0;
  }
  return 0;
}

function formatCooldownClock(totalSeconds: number): string {
  const clamped = Math.max(0, Math.ceil(totalSeconds));
  const mins = Math.floor(clamped / 60);
  const secs = clamped % 60;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}

function cleanError(error: unknown, fallback = '操作失败'): string {
  return normalizeErrorMessage(error) || fallback;
}

function formatMoney(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—';
  const millis = Math.round(value * 1000);
  return millis % 10 !== 0 ? `$${value.toFixed(3)}` : `$${value.toFixed(2)}`;
}

// 价格档位至少保留 2 位小数，最多保留 4 位有效小数，防止邻近档位四舍五入后撞名。
function formatTierPrice(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—';
  const fixed4 = value.toFixed(4);
  const [intPart, fracPart = ''] = fixed4.split('.');
  const trimmedFrac = fracPart.replace(/0+$/u, '');
  const finalFrac = trimmedFrac.length >= 2 ? trimmedFrac : fracPart.slice(0, 2);
  return `$${intPart}.${finalFrac}`;
}

function tierOptionKey(tier: HeroSmsPriceTier): string {
  return tier.priceRaw?.trim() || tier.price.toFixed(4);
}

function formatRemaining(targetIsoOrDate: string | null | undefined, nowMs: number): string {
  if (!targetIsoOrDate) return '';
  const normalized = targetIsoOrDate.includes('T')
    ? targetIsoOrDate
    : targetIsoOrDate.replace(' ', 'T');
  const targetMs = Date.parse(normalized);
  if (!Number.isFinite(targetMs)) return '';
  const diffSec = Math.floor((targetMs - nowMs) / 1000);
  if (diffSec <= 0) return '已到期';
  const days = Math.floor(diffSec / 86400);
  const hours = Math.floor((diffSec % 86400) / 3600);
  const mins = Math.floor((diffSec % 3600) / 60);
  const secs = diffSec % 60;
  if (days > 0) return `剩余 ${days} 天`;
  if (hours > 0) return `剩余 ${hours} 小时`;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}

function formatShortTime(raw: string | null | undefined): string {
  if (!raw) return '';
  const normalized = raw.includes('T') ? raw : raw.replace(' ', 'T');
  const parsed = Date.parse(normalized);
  if (!Number.isFinite(parsed)) return '';
  return new Date(parsed).toLocaleString('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
}

function formatDetailTime(raw: string | null | undefined): string {
  if (!raw) return '';
  const normalized = raw.includes('T') ? raw : raw.replace(' ', 'T');
  const parsed = Date.parse(normalized);
  if (!Number.isFinite(parsed)) return '';
  return new Date(parsed).toLocaleString('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  });
}

interface CopyableTextProps {
  readonly display: string;
  readonly children?: React.ReactNode;
  readonly copyValue?: string;
  readonly label: string;
  readonly className: string;
  readonly dataCopied?: boolean;
  readonly reserveLabel?: string;
  readonly onCopy: (value: string, label: string) => void;
}

// 既支持单击整段复制，也保留原生鼠标划选/双击选中文本复制（划选时不触发整段覆盖）。
function CopyableText({
  display,
  children,
  copyValue,
  label,
  className,
  dataCopied,
  reserveLabel,
  onCopy,
}: CopyableTextProps): React.ReactElement {
  const targetValue = copyValue ?? display;
  return (
    <span
      role="button"
      tabIndex={0}
      className={className}
      data-copied={dataCopied ? 'true' : undefined}
      data-reserve-label={reserveLabel || undefined}
      title={`点击复制${label}，也可划选复制`}
      onClick={() => {
        const selected = window.getSelection?.()?.toString() ?? '';
        if (selected.length > 0) return;
        onCopy(targetValue, label);
      }}
      onKeyDown={e => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          onCopy(targetValue, label);
        }
      }}
    >
      {children ?? display}
    </span>
  );
}

const TIER_SPEC_CARD_WIDTH = 200;
const TIER_SPEC_CARD_GAP = 8;
const TIER_VIEWPORT_PADDING = 12;
const TIER_TITLEBAR_SAFE_TOP = 42;

interface TierSpecCardPosition {
  readonly side: 'right' | 'left';
  readonly left: number;
  readonly top: number;
  readonly positioned: boolean;
}

interface PriceTierPickerProps {
  readonly value: string;
  readonly row: HeroSmsActivationPrice;
  readonly tiers: readonly HeroSmsPriceTier[];
  readonly defaultPrice?: number | null;
  readonly defaultCount?: number;
  readonly defaultRetailPrice?: number | null;
  readonly onChange: (nextKey: string) => void;
}

function PriceTierPicker({
  value,
  row,
  tiers,
  defaultPrice,
  defaultCount,
  defaultRetailPrice,
  onChange,
}: PriceTierPickerProps): React.ReactElement {
  const [open, setOpen] = React.useState(false);
  const [highlightedKey, setHighlightedKey] = React.useState<string | null>(null);
  const [cardPosition, setCardPosition] = React.useState<TierSpecCardPosition>({
    side: 'right',
    left: 0,
    top: 0,
    positioned: false,
  });

  const actions = React.useRef<Popover.Root.Actions | null>(null);
  const popupRef = React.useRef<HTMLDivElement | null>(null);
  const cardRef = React.useRef<HTMLElement | null>(null);
  const optionElsRef = React.useRef(new Map<string, HTMLDivElement>());
  const previouslyOpen = React.useRef(false);
  const listFadeRef = useScrollFadeRef('y', 18, 22);

  const optionKeys = React.useMemo(
    () => ['default', ...tiers.map(tierOptionKey)],
    [tiers],
  );
  const tierByKey = React.useMemo(
    () => new Map(tiers.map((tier, index) => [tierOptionKey(tier), { tier, index }] as const)),
    [tiers],
  );
  const selectedTier = value === 'default' ? null : (tierByKey.get(value)?.tier ?? null);

  const closeMenu = React.useCallback(() => {
    setOpen(false);
    setHighlightedKey(null);
  }, []);

  React.useEffect(() => {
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

  React.useEffect(() => {
    if (!open) return undefined;
    if (typeof requestAnimationFrame !== 'function') return undefined;
    const frame = requestAnimationFrame(() => {
      const el = optionElsRef.current.get(value);
      if (el && typeof el.scrollIntoView === 'function') {
        el.scrollIntoView({ block: 'nearest' });
      }
    });
    return () => { if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame); };
  }, [open, value]);

  const handleOpenChange = React.useCallback((next: boolean) => {
    if (next) {
      setHighlightedKey(optionKeys.includes(value) ? value : 'default');
      setOpen(true);
    } else {
      closeMenu();
    }
  }, [closeMenu, optionKeys, value]);

  const handleSelect = React.useCallback((nextKey: string) => {
    closeMenu();
    onChange(nextKey);
  }, [closeMenu, onChange]);

  const moveHighlight = React.useCallback((direction: 1 | -1) => {
    if (!optionKeys.length) return;
    setHighlightedKey(prev => {
      const curIdx = prev === null ? -1 : optionKeys.indexOf(prev);
      const nextIdx = direction === 1
        ? (curIdx < 0 ? 0 : (curIdx + 1) % optionKeys.length)
        : (curIdx <= 0 ? optionKeys.length - 1 : curIdx - 1);
      const nextKey = optionKeys[nextIdx] ?? 'default';
      const el = optionElsRef.current.get(nextKey);
      if (el && typeof el.scrollIntoView === 'function') {
        el.scrollIntoView({ block: 'nearest' });
      }
      return nextKey;
    });
  }, [optionKeys]);

  const handlePopupKeyDown = React.useCallback((event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
      return;
    }
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      moveHighlight(1);
      return;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      moveHighlight(-1);
      return;
    }
    if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
      if (highlightedKey && optionKeys.includes(highlightedKey)) {
        event.preventDefault();
        handleSelect(highlightedKey);
      }
    }
  }, [closeMenu, handleSelect, highlightedKey, moveHighlight, optionKeys]);

  const specData = React.useMemo(() => {
    if (!open || !highlightedKey) return null;
    if (highlightedKey === 'default') {
      const effectivePrice = defaultPrice !== undefined ? defaultPrice : row.price;
      const effectiveCount = defaultCount ?? row.count;
      const effectiveRetail = defaultRetailPrice !== undefined ? defaultRetailPrice : row.retailPrice;
      return {
        isDefault: true as const,
        price: effectivePrice,
        count: effectiveCount,
        low: effectiveCount <= 20,
        retailPrice: effectiveRetail,
      };
    }
    const found = tierByKey.get(highlightedKey);
    if (!found) return null;
    const { tier } = found;
    return {
      isDefault: false as const,
      price: null as number | null,
      count: tier.count,
      low: tier.count <= 20,
      retailPrice: null as number | null,
    };
  }, [defaultCount, defaultPrice, defaultRetailPrice, highlightedKey, open, row.count, row.price, row.retailPrice, tierByKey]);

  const updateCardPosition = React.useCallback(() => {
    const popupEl = popupRef.current;
    if (!popupEl || typeof popupEl.getBoundingClientRect !== 'function') return;
    const rect = popupEl.getBoundingClientRect();
    if (!rect || (rect.width === 0 && rect.height === 0)) {
      setCardPosition(prev => (prev.positioned ? { side: 'right', left: 0, top: 0, positioned: false } : prev));
      return;
    }
    const vw = typeof window !== 'undefined' ? window.innerWidth : 0;
    const vh = typeof window !== 'undefined' ? window.innerHeight : 0;
    const rightSpace = vw - rect.right - TIER_VIEWPORT_PADDING;
    const leftSpace = rect.left - TIER_VIEWPORT_PADDING;
    const cardNeed = TIER_SPEC_CARD_WIDTH + TIER_SPEC_CARD_GAP;

    // 窄视口左右两侧都放不下卡片时不遮挡下拉菜单。
    if (vw > 0 && Math.max(rightSpace, leftSpace) < cardNeed) {
      setCardPosition(prev => (prev.positioned ? { side: 'right', left: 0, top: 0, positioned: false } : prev));
      return;
    }

    const side: 'right' | 'left' = rightSpace >= cardNeed || rightSpace >= leftSpace ? 'right' : 'left';
    const rawLeft = side === 'right'
      ? rect.right + TIER_SPEC_CARD_GAP
      : rect.left - TIER_SPEC_CARD_GAP - TIER_SPEC_CARD_WIDTH;
    const left = vw > 0
      ? Math.round(Math.max(TIER_VIEWPORT_PADDING, Math.min(rawLeft, vw - TIER_SPEC_CARD_WIDTH - TIER_VIEWPORT_PADDING)))
      : Math.round(rawLeft);

    const cardH = cardRef.current?.offsetHeight || 40;
    const activeRowEl = highlightedKey ? optionElsRef.current.get(highlightedKey) : null;
    const activeRowRect = activeRowEl?.getBoundingClientRect?.();
    const targetTop = activeRowRect && activeRowRect.height > 0
      ? activeRowRect.top + (activeRowRect.height - cardH) / 2
      : rect.top;
    const minTop = Math.max(TIER_TITLEBAR_SAFE_TOP, rect.top);
    const popupMaxTop = Math.max(minTop, rect.bottom - cardH);
    const viewportMaxTop = vh > 0 ? Math.max(TIER_TITLEBAR_SAFE_TOP, vh - cardH - TIER_VIEWPORT_PADDING) : popupMaxTop;
    const maxTop = Math.min(popupMaxTop, viewportMaxTop);
    const top = Math.round(Math.max(minTop, Math.min(targetTop, maxTop)));

    setCardPosition(prev => (
      prev.side === side && prev.left === left && prev.top === top && prev.positioned
        ? prev
        : { side, left, top, positioned: true }
    ));
  }, [highlightedKey]);

  React.useLayoutEffect(() => {
    if (!open || !specData) return undefined;
    updateCardPosition();
    let frame = 0;
    if (typeof requestAnimationFrame === 'function') {
      frame = requestAnimationFrame(updateCardPosition);
    }
    const popupEl = popupRef.current;
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(updateCardPosition) : null;
    if (popupEl && ro) ro.observe(popupEl);
    if (cardRef.current && ro) ro.observe(cardRef.current);
    window.addEventListener('resize', updateCardPosition);
    window.addEventListener('scroll', updateCardPosition, true);
    return () => {
      if (frame && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame);
      ro?.disconnect();
      window.removeEventListener('resize', updateCardPosition);
      window.removeEventListener('scroll', updateCardPosition, true);
    };
  }, [open, specData, tiers.length, updateCardPosition]);

  const companionCard = open && specData && typeof document !== 'undefined' && document.body
    ? createPortal(
      <aside
        ref={cardRef}
        className="model-spec-card sms-tier-spec-card"
        data-side={cardPosition.side}
        data-visible={cardPosition.positioned ? 'true' : 'false'}
        style={{ left: `${cardPosition.left}px`, top: `${cardPosition.top}px` }}
        aria-live="polite"
      >
        <div className="model-spec-grid">
          {specData.isDefault && specData.price !== null && Number.isFinite(specData.price) && (
            <>
              <span className="model-spec-key">默认价格</span>
              <span className="model-spec-val mono">{formatTierPrice(specData.price)}</span>
            </>
          )}
          <span className="model-spec-key">当前余量</span>
          <span className={`model-spec-val mono${specData.low ? ' is-low' : ''}`}>
            {specData.count.toLocaleString('zh-CN')}
          </span>
          {specData.isDefault && specData.retailPrice !== null && Number.isFinite(specData.retailPrice) && (
            <>
              <span className="model-spec-key">参考零售价</span>
              <span className="model-spec-val mono">{formatTierPrice(specData.retailPrice)}</span>
            </>
          )}
        </div>
      </aside>,
      document.body,
    )
    : null;

  return (
    <div className="sms-duration-select sms-tier-select">
      <Popover.Root open={open} onOpenChange={handleOpenChange} actionsRef={actions}>
        <Popover.Trigger
          type="button"
          className="xwx-choice-trigger"
          aria-label="价格档位"
          aria-haspopup="listbox"
          onKeyDown={event => {
            if (!open && event.key === 'ArrowDown') {
              event.preventDefault();
              handleOpenChange(true);
            }
          }}
        >
          <span className="xwx-choice-value">
            {selectedTier ? <span className="mono">{formatTierPrice(selectedTier.price)}</span> : '默认分配'}
          </span>
          <span className="xwx-choice-icon" aria-hidden="true">
            <ChevronDown className="size-4" aria-hidden="true" />
          </span>
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Positioner
            className="xwx-choice-positioner sms-tier-menu"
            side="bottom"
            align="end"
            sideOffset={4}
            collisionPadding={{ top: 41, right: 5, bottom: 5, left: 5 }}
            collisionAvoidance={{ side: 'flip', align: 'shift', fallbackAxisSide: 'none' }}
          >
            <Popover.Popup
              ref={popupRef}
              className="xwx-combobox-popup xwx-choice-popup sms-tier-picker-popup"
              aria-label="价格档位"
              onKeyDown={handlePopupKeyDown}
            >
              <div
                ref={listFadeRef}
                className="xwx-choice-list sms-tier-picker-list"
                role="listbox"
                aria-label="价格档位"
              >
                <div
                  key="default"
                  ref={node => {
                    if (node) optionElsRef.current.set('default', node);
                    else optionElsRef.current.delete('default');
                  }}
                  role="option"
                  aria-selected={value === 'default'}
                  data-tier-key="default"
                  data-highlighted={highlightedKey === 'default' ? 'true' : undefined}
                  className="xwx-combobox-item xwx-choice-item sms-tier-picker-option"
                  onPointerEnter={() => setHighlightedKey('default')}
                  onPointerMove={() => { if (highlightedKey !== 'default') setHighlightedKey('default'); }}
                  onClick={() => handleSelect('default')}
                >
                  <span className="xwx-choice-indicator sms-tier-picker-check" aria-hidden="true">
                    {value === 'default' && <Check size={14} aria-hidden="true" />}
                  </span>
                  <span className="xwx-choice-text">
                    <span className="sms-tier-opt-price">默认分配</span>
                  </span>
                </div>

                {tiers.map(tier => {
                  const key = tierOptionKey(tier);
                  const isSelected = value === key;
                  const isHighlighted = highlightedKey === key;
                  const low = tier.count <= 20;
                  return (
                    <div
                      key={key}
                      ref={node => {
                        if (node) optionElsRef.current.set(key, node);
                        else optionElsRef.current.delete(key);
                      }}
                      role="option"
                      aria-selected={isSelected}
                      data-tier-key={key}
                      data-highlighted={isHighlighted ? 'true' : undefined}
                      data-low-stock={low ? 'true' : undefined}
                      className="xwx-combobox-item xwx-choice-item sms-tier-picker-option"
                      onPointerEnter={() => setHighlightedKey(key)}
                      onPointerMove={() => { if (highlightedKey !== key) setHighlightedKey(key); }}
                      onClick={() => handleSelect(key)}
                    >
                      <span className="xwx-choice-indicator sms-tier-picker-check" aria-hidden="true">
                        {isSelected && <Check size={14} aria-hidden="true" />}
                      </span>
                      <span className="xwx-choice-text">
                        <span className="sms-tier-opt-price mono">{formatTierPrice(tier.price)}</span>
                      </span>
                    </div>
                  );
                })}
              </div>
            </Popover.Popup>
          </Popover.Positioner>
        </Popover.Portal>
      </Popover.Root>
      {companionCard}
    </div>
  );
}

interface OperatorPickerProps {
  readonly value: string;
  readonly offers: readonly HeroSmsOperatorOffer[];
  readonly loading?: boolean;
  readonly onChange: (nextCode: string) => void;
}

function OperatorPicker({ value, offers, loading = false, onChange }: OperatorPickerProps): React.ReactElement {
  const [open, setOpen] = React.useState(false);
  const [highlightedCode, setHighlightedCode] = React.useState<string | null>(null);
  const [cardPosition, setCardPosition] = React.useState<TierSpecCardPosition>({
    side: 'right',
    left: 0,
    top: 0,
    positioned: false,
  });
  const actions = React.useRef<Popover.Root.Actions | null>(null);
  const popupRef = React.useRef<HTMLDivElement | null>(null);
  const cardRef = React.useRef<HTMLElement | null>(null);
  const optionElsRef = React.useRef(new Map<string, HTMLDivElement>());
  const previouslyOpen = React.useRef(false);
  const listFadeRef = useScrollFadeRef('y', 18, 22);

  const offerByCode = React.useMemo(
    () => new Map(offers.map(item => [item.code, item] as const)),
    [offers],
  );
  const optionCodes = React.useMemo(() => offers.map(item => item.code), [offers]);

  const closeMenu = React.useCallback(() => {
    setOpen(false);
    setHighlightedCode(null);
  }, []);

  React.useEffect(() => {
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

  React.useEffect(() => {
    if (!open) return undefined;
    if (typeof requestAnimationFrame !== 'function') return undefined;
    const frame = requestAnimationFrame(() => {
      const el = optionElsRef.current.get(value);
      if (el && typeof el.scrollIntoView === 'function') {
        el.scrollIntoView({ block: 'nearest' });
      }
    });
    return () => { if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame); };
  }, [open, value]);

  const handleOpenChange = React.useCallback((next: boolean) => {
    if (next) {
      setHighlightedCode(optionCodes.includes(value) ? value : (optionCodes[0] ?? null));
      setOpen(true);
    } else {
      closeMenu();
    }
  }, [closeMenu, optionCodes, value]);

  const handleSelect = React.useCallback((code: string) => {
    closeMenu();
    onChange(code);
  }, [closeMenu, onChange]);

  const moveHighlight = React.useCallback((direction: 1 | -1) => {
    if (!optionCodes.length) return;
    setHighlightedCode(prev => {
      const curIdx = prev === null ? -1 : optionCodes.indexOf(prev);
      const nextIdx = direction === 1
        ? (curIdx < 0 ? 0 : (curIdx + 1) % optionCodes.length)
        : (curIdx <= 0 ? optionCodes.length - 1 : curIdx - 1);
      const nextCode = optionCodes[nextIdx] ?? optionCodes[0]!;
      const el = optionElsRef.current.get(nextCode);
      if (el && typeof el.scrollIntoView === 'function') el.scrollIntoView({ block: 'nearest' });
      return nextCode;
    });
  }, [optionCodes]);

  const handlePopupKeyDown = React.useCallback((event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closeMenu();
      return;
    }
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      moveHighlight(1);
      return;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      moveHighlight(-1);
      return;
    }
    if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
      if (highlightedCode && optionCodes.includes(highlightedCode)) {
        event.preventDefault();
        handleSelect(highlightedCode);
      }
    }
  }, [closeMenu, handleSelect, highlightedCode, moveHighlight, optionCodes]);

  const highlightedOffer = open && highlightedCode ? (offerByCode.get(highlightedCode) ?? null) : null;

  const updateCardPosition = React.useCallback(() => {
    const popupEl = popupRef.current;
    if (!popupEl || typeof popupEl.getBoundingClientRect !== 'function') return;
    const rect = popupEl.getBoundingClientRect();
    if (!rect || (rect.width === 0 && rect.height === 0)) {
      setCardPosition(prev => (prev.positioned ? { side: 'right', left: 0, top: 0, positioned: false } : prev));
      return;
    }
    const vw = typeof window !== 'undefined' ? window.innerWidth : 0;
    const vh = typeof window !== 'undefined' ? window.innerHeight : 0;
    const rightSpace = vw - rect.right - TIER_VIEWPORT_PADDING;
    const leftSpace = rect.left - TIER_VIEWPORT_PADDING;
    const cardNeed = TIER_SPEC_CARD_WIDTH + TIER_SPEC_CARD_GAP;

    if (vw > 0 && Math.max(rightSpace, leftSpace) < cardNeed) {
      setCardPosition(prev => (prev.positioned ? { side: 'right', left: 0, top: 0, positioned: false } : prev));
      return;
    }

    const side: 'right' | 'left' = rightSpace >= cardNeed || rightSpace >= leftSpace ? 'right' : 'left';
    const rawLeft = side === 'right'
      ? rect.right + TIER_SPEC_CARD_GAP
      : rect.left - TIER_SPEC_CARD_GAP - TIER_SPEC_CARD_WIDTH;
    const left = vw > 0
      ? Math.round(Math.max(TIER_VIEWPORT_PADDING, Math.min(rawLeft, vw - TIER_SPEC_CARD_WIDTH - TIER_VIEWPORT_PADDING)))
      : Math.round(rawLeft);

    const cardH = cardRef.current?.offsetHeight || 64;
    const activeRowEl = highlightedCode ? optionElsRef.current.get(highlightedCode) : null;
    const activeRowRect = activeRowEl?.getBoundingClientRect?.();
    const targetTop = activeRowRect && activeRowRect.height > 0
      ? activeRowRect.top + (activeRowRect.height - cardH) / 2
      : rect.top;
    const minTop = Math.max(TIER_TITLEBAR_SAFE_TOP, rect.top);
    const popupMaxTop = Math.max(minTop, rect.bottom - cardH);
    const viewportMaxTop = vh > 0 ? Math.max(TIER_TITLEBAR_SAFE_TOP, vh - cardH - TIER_VIEWPORT_PADDING) : popupMaxTop;
    const maxTop = Math.min(popupMaxTop, viewportMaxTop);
    const top = Math.round(Math.max(minTop, Math.min(targetTop, maxTop)));

    setCardPosition(prev => (
      prev.side === side && prev.left === left && prev.top === top && prev.positioned
        ? prev
        : { side, left, top, positioned: true }
    ));
  }, [highlightedCode]);

  React.useLayoutEffect(() => {
    if (!open || !highlightedOffer) return undefined;
    updateCardPosition();
    let frame = 0;
    if (typeof requestAnimationFrame === 'function') {
      frame = requestAnimationFrame(updateCardPosition);
    }
    const popupEl = popupRef.current;
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(updateCardPosition) : null;
    if (popupEl && ro) ro.observe(popupEl);
    if (cardRef.current && ro) ro.observe(cardRef.current);
    window.addEventListener('resize', updateCardPosition);
    window.addEventListener('scroll', updateCardPosition, true);
    return () => {
      if (frame && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame);
      ro?.disconnect();
      window.removeEventListener('resize', updateCardPosition);
      window.removeEventListener('scroll', updateCardPosition, true);
    };
  }, [highlightedOffer, offers.length, open, updateCardPosition]);

  const highlightedRatePct = highlightedOffer?.rate !== null
    && highlightedOffer?.rate !== undefined
    && Number.isFinite(highlightedOffer.rate)
    ? Math.round(highlightedOffer.rate)
    : null;

  const companionCard = open && highlightedOffer && typeof document !== 'undefined' && document.body
    ? createPortal(
      <aside
        ref={cardRef}
        className="model-spec-card sms-spec-card sms-operator-spec-card"
        data-side={cardPosition.side}
        data-visible={cardPosition.positioned ? 'true' : 'false'}
        style={{ left: `${cardPosition.left}px`, top: `${cardPosition.top}px` }}
        aria-live="polite"
      >
        <div className="model-spec-grid">
          {highlightedRatePct !== null && (
            <>
              <span className="model-spec-key">近 24 小时到达率</span>
              <span
                className={`model-spec-val mono${highlightedRatePct >= 40 ? ' is-good' : highlightedRatePct < 15 ? ' is-low' : ''}`}
              >
                {highlightedRatePct}%
              </span>
            </>
          )}
          <span className="model-spec-key">当前余量</span>
          <span className={`model-spec-val mono${highlightedOffer.count <= 20 ? ' is-low' : ''}`}>
            {highlightedOffer.count.toLocaleString('zh-CN')}
          </span>
          {highlightedOffer.price !== null && highlightedOffer.price !== undefined && Number.isFinite(highlightedOffer.price) && (
            <>
              <span className="model-spec-key">默认价格</span>
              <span className="model-spec-val mono">{formatTierPrice(highlightedOffer.price)}</span>
            </>
          )}
        </div>
      </aside>,
      document.body,
    )
    : null;

  const selectedLabel = formatOperatorName(value);

  return (
    <div className="sms-duration-select sms-operator-select">
      <Popover.Root open={open} onOpenChange={handleOpenChange} actionsRef={actions}>
        <Popover.Trigger
          type="button"
          className="xwx-choice-trigger"
          aria-label="运营商"
          aria-haspopup="listbox"
          aria-busy={loading || undefined}
          onKeyDown={event => {
            if (!open && event.key === 'ArrowDown') {
              event.preventDefault();
              handleOpenChange(true);
            }
          }}
        >
          <span className="xwx-choice-value">{selectedLabel}</span>
          <span className="xwx-choice-icon" aria-hidden="true">
            {loading
              ? <Loader2 className="size-4 sms-trigger-spinner" aria-hidden="true" />
              : <ChevronDown className="size-4" aria-hidden="true" />}
          </span>
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Positioner
            className="xwx-choice-positioner sms-tier-menu"
            side="bottom"
            align="end"
            sideOffset={4}
            collisionPadding={{ top: 41, right: 5, bottom: 5, left: 5 }}
            collisionAvoidance={{ side: 'flip', align: 'shift', fallbackAxisSide: 'none' }}
          >
            <Popover.Popup
              ref={popupRef}
              className="xwx-combobox-popup xwx-choice-popup sms-tier-picker-popup"
              aria-label="运营商"
              onKeyDown={handlePopupKeyDown}
            >
              <div
                ref={listFadeRef}
                className="xwx-choice-list sms-tier-picker-list"
                role="listbox"
                aria-label="运营商"
              >
                {offers.map(offer => {
                  const isSelected = offer.code === value;
                  const isHighlighted = highlightedCode === offer.code;
                  return (
                    <div
                      key={offer.code}
                      ref={node => {
                        if (node) optionElsRef.current.set(offer.code, node);
                        else optionElsRef.current.delete(offer.code);
                      }}
                      role="option"
                      aria-selected={isSelected}
                      data-operator-code={offer.code}
                      data-highlighted={isHighlighted ? 'true' : undefined}
                      className="xwx-combobox-item xwx-choice-item sms-tier-picker-option sms-operator-option"
                      onPointerEnter={() => setHighlightedCode(offer.code)}
                      onPointerMove={() => { if (highlightedCode !== offer.code) setHighlightedCode(offer.code); }}
                      onClick={() => handleSelect(offer.code)}
                    >
                      <span className="xwx-choice-indicator sms-tier-picker-check" aria-hidden="true">
                        {isSelected && <Check size={14} aria-hidden="true" />}
                      </span>
                      <span className="xwx-choice-text">
                        <span className="sms-operator-option-name">{formatOperatorName(offer.code)}</span>
                      </span>
                    </div>
                  );
                })}
              </div>
            </Popover.Popup>
          </Popover.Positioner>
        </Popover.Portal>
      </Popover.Root>
      {companionCard}
    </div>
  );
}

const COUNTRY_SKELETON_WIDTHS: readonly number[] = [72, 96, 60, 108, 66, 86, 56, 92];
const PLATFORM_SKELETON_WIDTHS: readonly number[] = [64, 72, 56, 60, 88, 52, 76, 68, 80, 62, 74, 58];

interface ServicePopoverProps {
  readonly value: string;
  readonly label: string;
  readonly services: readonly HeroSmsService[];
  readonly loading?: boolean;
  readonly onSelect: (code: string) => void;
}

function ServicePopover({ value, label, services, loading = false, onSelect }: ServicePopoverProps): React.ReactElement {
  const [open, setOpen] = React.useState(false);
  const [query, setQuery] = React.useState('');

  const filtered = React.useMemo(
    () => filterAndRankServices(services, query),
    [query, services],
  );

  const handleOpenChange = React.useCallback((next: boolean) => {
    setOpen(next);
    if (!next) setQuery('');
  }, []);

  const choose = React.useCallback((code: string) => {
    onSelect(code);
    setOpen(false);
    setQuery('');
  }, [onSelect]);

  const listFadeRef = useScrollFadeRef('y');
  return (
    <Popover.Root open={open} onOpenChange={handleOpenChange}>
      <Popover.Trigger
        type="button"
        className="xwx-choice-trigger sms-service-trigger"
        aria-label="切换业务"
        aria-busy={loading || undefined}
      >
        <span className="sms-choice-leading">
          <ServiceIcon code={value} name={label} />
          <span className="xwx-choice-value">{label || '选择业务'}</span>
        </span>
        {loading
          ? <Loader2 className="size-4 xwx-choice-icon sms-trigger-spinner" aria-hidden="true" />
          : <ChevronDown className="size-4 xwx-choice-icon" aria-hidden="true" />}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner className="tp-switch-positioner" side="bottom" align="start" sideOffset={4}>
          <Popover.Popup className="sms-service-popup" aria-label="业务选择">
            <div className="sms-service-search">
              <SearchInput
                label="搜索平台"
                value={query}
                autoFocus
                onChange={e => setQuery(e.currentTarget.value)}
                onKeyDown={e => {
                  if (e.key === 'Enter' && !e.nativeEvent.isComposing && filtered.length > 0) {
                    e.preventDefault();
                    choose(filtered[0]!.code);
                  }
                }}
              />
            </div>
            <div ref={listFadeRef} className="sms-service-list" role="listbox" aria-label="可选业务">
              {filtered.map(svc => {
                const selected = svc.code === value;
                return (
                  <button
                    key={svc.code}
                    type="button"
                    role="option"
                    aria-selected={selected}
                    className="sms-service-option"
                    data-selected={selected ? 'true' : undefined}
                    onClick={() => choose(svc.code)}
                  >
                    <span className="sms-service-option-main">
                      <ServiceIcon code={svc.code} name={svc.name} />
                      <span>{svc.name}</span>
                    </span>
                    {selected && <Check size={14} className="sms-service-check" aria-hidden="true" />}
                  </button>
                );
              })}
              {filtered.length === 0 && (
                <p className="sms-service-empty">无匹配平台</p>
              )}
            </div>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}

export function HeroSmsTool({ active, expanded, setExpanded }: Props): React.ReactElement {
  const { api } = useBridge();
  return (
    <HeroSmsToolView
      active={active}
      expanded={expanded}
      setExpanded={setExpanded}
      heroSmsCall={api.heroSms}
      copyText={api.copyText}
    />
  );
}

export function HeroSmsToolView({
  active,
  expanded,
  setExpanded,
  heroSmsCall,
  copyText: nativeCopyText,
  standalone = false,
  headerActions,
  hideNotifyTrigger = false,
  notifyPrefs: controlledNotifyPrefs,
  onToggleDesktopNotify: externalToggleDesktopNotify,
  onToggleAutoCopy: externalToggleAutoCopy,
}: HeroSmsToolViewProps): React.ReactElement {
  const confirm = useConfirm();
  const platformsScrollFadeRef = useScrollFadeRef('y');
  const pricesScrollFadeRef = useScrollFadeRef('y');

  const [tab, setTab] = React.useState<TabId>('activation');
  const [focusedActivationId, setFocusedActivationId] = React.useState<string | null>(null);
  const [codeDetailsOpen, setCodeDetailsOpen] = React.useState(false);
  const [settingsOpen, setSettingsOpen] = React.useState(false);
  const [notifyPrefsOpen, setNotifyPrefsOpen] = React.useState(false);
  const [internalNotifyPrefs, setInternalNotifyPrefs] = React.useState<HeroSmsNotifyPrefs>(() => loadHeroSmsNotifyPrefs());
  const notifyPrefs = controlledNotifyPrefs ?? internalNotifyPrefs;
  const notifyPrefsRef = React.useRef<HeroSmsNotifyPrefs>(notifyPrefs);
  notifyPrefsRef.current = notifyPrefs;
  const [copiedCodeKey, setCopiedCodeKey] = React.useState('');
  const [setupRelayOpen, setSetupRelayOpen] = React.useState(false);

  // 配置状态
  const [config, setConfig] = React.useState<HeroSmsConfig | null>(null);
  const [configLoading, setConfigLoading] = React.useState(false);
  const [configError, setConfigError] = React.useState('');
  const [keyDraft, setKeyDraft] = React.useState('');
  const [baseUrlDraft, setBaseUrlDraft] = React.useState('');
  const [savingConfig, setSavingConfig] = React.useState(false);
  const [clearingKey, setClearingKey] = React.useState(false);

  // 余额与目录
  const [balance, setBalance] = React.useState<number | null>(null);
  const [balanceError, setBalanceError] = React.useState('');
  const [catalog, setCatalog] = React.useState<HeroSmsCatalog | null>(null);
  const [catalogLoading, setCatalogLoading] = React.useState(false);
  const [catalogError, setCatalogError] = React.useState('');

  // 接码与购买弹窗状态
  const [activations, setActivations] = React.useState<readonly HeroSmsActivationOrder[]>([]);
  const [activationsError, setActivationsError] = React.useState('');
  const [selectedService, setSelectedService] = React.useState('');
  const [serviceQuery, setServiceQuery] = React.useState('');
  const [countryQuery, setCountryQuery] = React.useState('');
  const [countrySort, setCountrySort] = React.useState<CountrySort>('recommended');
  const [showAllCountries, setShowAllCountries] = React.useState(false);
  const [prices, setPrices] = React.useState<readonly HeroSmsActivationPrice[]>([]);
  const [pricesService, setPricesService] = React.useState('');
  const [pricesLoading, setPricesLoading] = React.useState(false);
  const [pricesError, setPricesError] = React.useState('');
  const [pricesTiersDegraded, setPricesTiersDegraded] = React.useState(false);
  const [orderingCountry, setOrderingCountry] = React.useState<number | null>(null);
  const [busyActivationId, setBusyActivationId] = React.useState('');
  const [copiedPhoneOrderId, setCopiedPhoneOrderId] = React.useState('');
  const [purchaseRow, setPurchaseRow] = React.useState<HeroSmsActivationPrice | null>(null);
  const purchaseRowRef = React.useRef<HeroSmsActivationPrice | null>(null);
  purchaseRowRef.current = purchaseRow;
  const [purchaseVerification, setPurchaseVerification] = React.useState<VerificationMode>('0');
  const [purchaseDuration, setPurchaseDuration] = React.useState('20m');
  const [purchaseOperator, setPurchaseOperator] = React.useState('any');
  const [purchaseOperatorOffers, setPurchaseOperatorOffers] = React.useState<readonly HeroSmsOperatorOffer[]>([]);
  const [purchaseOperatorsState, setPurchaseOperatorsState] = React.useState<'idle' | 'loading' | 'v1' | 'legacy'>('idle');
  const [purchaseOperatorsLoading, setPurchaseOperatorsLoading] = React.useState(false);
  const [purchaseTierKey, setPurchaseTierKey] = React.useState('default');
  const [hoveredCountryRow, setHoveredCountryRow] = React.useState<HeroSmsActivationPrice | null>(null);
  const [countryCardPos, setCountryCardPos] = React.useState<TierSpecCardPosition>({
    side: 'right',
    left: 0,
    top: 0,
    positioned: false,
  });
  const pricesScrollElRef = React.useRef<HTMLDivElement | null>(null);
  const hoveredCountryElRef = React.useRef<HTMLButtonElement | null>(null);
  const countryCardRef = React.useRef<HTMLElement | null>(null);
  const operatorOffersCacheRef = React.useRef(
    new Map<string, { offers: HeroSmsOperatorOffer[]; recommended: string; fetchedAt: number }>(),
  );
  const verifySegRef = React.useRef<HTMLDivElement>(null);
  const verifyPillRef = React.useRef<HTMLSpanElement>(null);
  const effectivePurchaseVerification = purchaseDuration !== '20m' ? '0' : purchaseVerification;
  useSlidingIndicator(verifySegRef, verifyPillRef, '[data-active="true"]', effectivePurchaseVerification, {
    axis: 'x',
    deps: [purchaseRow !== null, purchaseDuration],
  });
  const [purchaseRentOffer, setPurchaseRentOffer] = React.useState<{ code: string; name: string; cost: number } | null>(null);
  const [purchaseRentLoading, setPurchaseRentLoading] = React.useState(false);
  const [purchaseRentError, setPurchaseRentError] = React.useState('');
  const [submittingPurchase, setSubmittingPurchase] = React.useState(false);

  // 租号状态
  const [rents, setRents] = React.useState<readonly HeroSmsRentOrder[]>([]);
  const [rentsError, setRentsError] = React.useState('');
  const [busyRentId, setBusyRentId] = React.useState('');

  // 租号收件箱与续租展开态
  const [openInboxId, setOpenInboxId] = React.useState('');
  const [rentInboxes, setRentInboxes] = React.useState<Readonly<Record<string, HeroSmsRentStatus>>>({});
  const [loadingInboxId, setLoadingInboxId] = React.useState('');
  const [inboxErrors, setInboxErrors] = React.useState<Readonly<Record<string, string>>>({});
  const [extendRentId, setExtendRentId] = React.useState('');
  const [extendHours, setExtendHours] = React.useState('24');
  const [extendQuote, setExtendQuote] = React.useState<{ price: number | null; currency: string | null } | null>(null);
  const [extendQuoteLoading, setExtendQuoteLoading] = React.useState(false);
  const [extendQuoteError, setExtendQuoteError] = React.useState('');
  const [extendingRent, setExtendingRent] = React.useState(false);

  // 历史记录
  const [history, setHistory] = React.useState<readonly HeroSmsHistoryRecord[]>([]);
  const [historyQuery, setHistoryQuery] = React.useState('');
  const [historyError, setHistoryError] = React.useState('');

  // 倒计时
  const [nowMs, setNowMs] = React.useState(() => Date.now());

  const mountedRef = React.useRef(true);
  const initializedRef = React.useRef(false);
  const priceEpochRef = React.useRef(0);
  const operatorEpochRef = React.useRef(0);
  const userPickedOperatorRef = React.useRef(false);
  const lastPurchaseSpecRef = React.useRef<{
    service: string;
    countryId: number;
    operator: string;
    maxPrice?: number;
    maxPriceRaw?: string;
    fixedPrice?: boolean;
    verification: VerificationMode;
  } | null>(null);
  const rentCatalogEpochRef = React.useRef(0);
  const extendQuoteEpochRef = React.useRef(0);
  const inboxEpochRef = React.useRef(0);
  const copiedCodeTimerRef = React.useRef<ReturnType<typeof setTimeout> | null>(null);
  const autoFinishedIdsRef = React.useRef<Set<string>>(new Set());
  const armedRetryCodeRef = React.useRef<Map<string, string>>(new Map());
  const seenActivationCodesRef = React.useRef<Map<string, Set<string>>>(new Map());
  const activationsSeededRef = React.useRef(false);
  const seenRentMessageIdsRef = React.useRef<Map<string, Set<string>>>(new Map());
  const seededRentInboxIdsRef = React.useRef<Set<string>>(new Set());
  const activationsRef = React.useRef<readonly HeroSmsActivationOrder[]>(activations);
  activationsRef.current = activations;
  const rentsRef = React.useRef<readonly HeroSmsRentOrder[]>(rents);
  rentsRef.current = rents;
  const historyEndDateByIdRef = React.useRef<Map<string, string>>(new Map());

  React.useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      priceEpochRef.current++;
      operatorEpochRef.current++;
      rentCatalogEpochRef.current++;
      extendQuoteEpochRef.current++;
      inboxEpochRef.current++;
      if (copiedCodeTimerRef.current) {
        clearTimeout(copiedCodeTimerRef.current);
        copiedCodeTimerRef.current = null;
      }
    };
  }, []);

  const copyRawText = React.useCallback(
    (value: string) => copyTextWithFallback(value, nativeCopyText),
    [nativeCopyText],
  );

  const copyText = React.useCallback((value: string, label: string) => {
    if (!value) return;
    void copyRawText(value).then(ok => {
      if (!mountedRef.current) return;
      showToast(ok ? `已复制${label}` : `复制${label}失败`, ok ? 'success' : 'error');
    });
  }, [copyRawText]);

  const copyCodeWithFeedback = React.useCallback((code: string, key: string) => {
    if (!code) return;
    void copyRawText(code).then(ok => {
      if (!mountedRef.current) return;
      if (ok) {
        if (copiedCodeTimerRef.current) clearTimeout(copiedCodeTimerRef.current);
        setCopiedCodeKey(key);
        copiedCodeTimerRef.current = setTimeout(() => {
          copiedCodeTimerRef.current = null;
          if (mountedRef.current) setCopiedCodeKey(cur => (cur === key ? '' : cur));
        }, CODE_COPIED_FLASH_MS);
        showToast(`验证码 ${code} 已复制`, 'success', `herosms-code-${code}`);
      } else {
        showToast('复制验证码失败', 'error');
      }
    });
  }, [copyRawText]);

  const handleToggleDesktopNotify = React.useCallback((enabled: boolean) => {
    if (externalToggleDesktopNotify) {
      externalToggleDesktopNotify(enabled);
      return;
    }
    setInternalNotifyPrefs(prev => {
      const next: HeroSmsNotifyPrefs = { ...prev, desktopNotify: enabled };
      notifyPrefsRef.current = next;
      saveHeroSmsNotifyPrefs(next);
      return next;
    });
    if (
      enabled
      && typeof Notification !== 'undefined'
      && Notification.permission === 'default'
      && typeof Notification.requestPermission === 'function'
    ) {
      void Promise.resolve(Notification.requestPermission()).catch(() => undefined);
    }
  }, [externalToggleDesktopNotify]);

  const handleToggleAutoCopy = React.useCallback((enabled: boolean) => {
    if (externalToggleAutoCopy) {
      externalToggleAutoCopy(enabled);
      return;
    }
    setInternalNotifyPrefs(prev => {
      const next: HeroSmsNotifyPrefs = { ...prev, autoCopy: enabled };
      notifyPrefsRef.current = next;
      saveHeroSmsNotifyPrefs(next);
      return next;
    });
  }, [externalToggleAutoCopy]);

  const deliverNewVerificationCode = React.useCallback((input: {
    readonly code: string;
    readonly serviceName: string;
    readonly phone: string;
  }) => {
    const { code, serviceName, phone } = input;
    if (!code) return;
    const prefs = notifyPrefsRef.current;
    const toastKey = `herosms-code-${code}`;

    if (
      prefs.desktopNotify
      && typeof Notification !== 'undefined'
      && Notification.permission === 'granted'
    ) {
      try {
        const body = phone ? `${serviceName} ${phone}：${code}` : `${serviceName}：${code}`;
        const notice = new Notification('HeroSMS 收到验证码', {
          body,
          tag: `xwxdeck-herosms-${code}`,
        });
        notice.onclick = () => {
          try { window.focus(); } catch { /* ignore */ }
          void copyRawText(code).then(ok => {
            if (!mountedRef.current) return;
            showToast(
              ok ? `验证码 ${code} 已复制` : '复制验证码失败',
              ok ? 'success' : 'error',
              toastKey,
            );
          });
          notice.close();
        };
      } catch {
        // Ignore Notification constructor errors and rely on single-slot Toast fallback below.
      }
    }

    if (prefs.autoCopy) {
      void copyRawText(code).then(ok => {
        if (!mountedRef.current) return;
        if (ok) {
          showToast(`验证码 ${code} 已复制`, 'success', toastKey);
        } else {
          showToast(`收到验证码 ${code}`, 'success', toastKey, {
            actionProps: {
              type: 'button',
              children: '复制',
              onClick: () => copyCodeWithFeedback(code, `toast:${code}`),
            },
          });
        }
      });
      return;
    }

    showToast(`收到验证码 ${code}`, 'success', toastKey, {
      actionProps: {
        type: 'button',
        children: '复制',
        onClick: () => copyCodeWithFeedback(code, `toast:${code}`),
      },
    });
  }, [copyCodeWithFeedback, copyRawText]);

  const loadHistory = React.useCallback(async (syncRemote = false) => {
    setHistoryError('');
    try {
      const res = (await heroSmsCall('getHistory', { syncRemote })) as {
        items?: HeroSmsHistoryRecord[];
      };
      if (!mountedRef.current) return;
      const items = Array.isArray(res?.items) ? res.items : [];
      const endDates = new Map<string, string>();
      for (const record of items) {
        if (record.kind === 'activation' && record.endDate) {
          endDates.set(record.id, record.endDate);
        }
      }
      historyEndDateByIdRef.current = endDates;
      setHistory(items);
      if (endDates.size > 0) {
        setActivations(prev => {
          let changed = false;
          const next = prev.map(item => {
            if (item.expiresAt) return item;
            const fallbackEnd = endDates.get(item.id);
            if (!fallbackEnd) return item;
            changed = true;
            return { ...item, expiresAt: fallbackEnd };
          });
          return changed ? next : prev;
        });
      }
    } catch (error) {
      if (!mountedRef.current) return;
      setHistoryError(cleanError(error, '历史记录加载失败'));
    }
  }, [heroSmsCall]);

  // 收到验证码后静默向平台结单并同步到本地记录，用户在“记录”中随时能找回号码与验证码。
  const autoFinishReceivedOrder = React.useCallback((id: string) => {
    if (autoFinishedIdsRef.current.has(id)) return;
    autoFinishedIdsRef.current.add(id);
    void heroSmsCall('setActivationStatus', { id, status: 6 })
      .then(() => {
        if (mountedRef.current) void loadHistory(false);
      })
      .catch(() => {
        if (mountedRef.current) void loadHistory(false);
      });
  }, [heroSmsCall, loadHistory]);

  const refreshBalance = React.useCallback(async () => {
    try {
      const res = (await heroSmsCall('getBalance')) as { balance?: number };
      if (!mountedRef.current) return;
      if (typeof res?.balance === 'number' && Number.isFinite(res.balance)) {
        setBalance(res.balance);
        setBalanceError('');
      }
    } catch (error) {
      if (!mountedRef.current) return;
      setBalanceError(cleanError(error, '余额读取失败'));
    }
  }, [heroSmsCall]);

  const loadCatalog = React.useCallback(async (force = false) => {
    setCatalogLoading(true);
    setCatalogError('');
    try {
      const res = (await heroSmsCall('getCatalog', { force })) as HeroSmsCatalog;
      if (!mountedRef.current) return;
      setCatalog(res);
    } catch (error) {
      if (!mountedRef.current) return;
      setCatalogError(cleanError(error, '业务目录加载失败'));
    } finally {
      if (mountedRef.current) setCatalogLoading(false);
    }
  }, [heroSmsCall]);

  const loadActiveActivations = React.useCallback(async () => {
    setActivationsError('');
    try {
      const res = (await heroSmsCall('listActiveActivations')) as { items?: HeroSmsActivationOrder[] };
      if (!mountedRef.current) return;
      const incoming = Array.isArray(res?.items) ? res.items : [];
      if (!activationsSeededRef.current) {
        activationsSeededRef.current = true;
        for (const item of incoming) {
          const initialCodes = item.codes.length > 0 ? item.codes : (item.code ? [item.code] : []);
          seenActivationCodesRef.current.set(item.id, new Set(initialCodes.filter(Boolean)));
        }
      } else {
        for (const item of incoming) {
          const itemCodes = (item.codes.length > 0 ? item.codes : (item.code ? [item.code] : [])).filter(Boolean);
          const existingSet = seenActivationCodesRef.current.get(item.id);
          if (!existingSet) {
            seenActivationCodesRef.current.set(item.id, new Set(itemCodes));
            continue;
          }
          const unseen = itemCodes.filter(c => !existingSet.has(c));
          for (const c of unseen) existingSet.add(c);
          const eligibleNotify = !standalone || item.isMine !== false || item.id === focusedActivationId;
          if (eligibleNotify && unseen.length > 0) {
            deliverNewVerificationCode({
              code: unseen.at(-1)!,
              serviceName: formatServiceName(item.service, item.serviceName) || 'HeroSMS',
              phone: formatPhone(item.phone, item.countryId).display,
            });
          }
        }
      }
      setActivations(prev => {
        const prevById = new Map(prev.map(item => [item.id, item]));
        return incoming.map(item => {
          const prior = prevById.get(item.id);
          const fallbackEnd = item.expiresAt ?? prior?.expiresAt ?? historyEndDateByIdRef.current.get(item.id) ?? null;
          const mergedTexts = [...(prior?.smsTexts ?? (prior?.smsText ? [prior.smsText] : []))];
          const incomingText = typeof item.smsText === 'string' ? item.smsText.trim() : '';
          if (incomingText && !mergedTexts.includes(incomingText)) mergedTexts.push(incomingText);
          return {
            ...item,
            expiresAt: fallbackEnd,
            smsText: incomingText || prior?.smsText || item.smsText,
            smsTexts: mergedTexts.length > 0 ? mergedTexts : item.smsTexts,
            receivedAt: item.receivedAt ?? prior?.receivedAt ?? null,
          };
        });
      });
      if (incoming.length > 0) {
        const eligible = standalone
          ? incoming.filter(item => item.isMine !== false)
          : incoming;
        const autoFocusCandidate =
          eligible.find(item => !item.code && item.codes.length === 0)
          ?? eligible[0];
        if (autoFocusCandidate) {
          setFocusedActivationId(cur => cur ?? autoFocusCandidate.id);
        }
      }
    } catch (error) {
      if (!mountedRef.current) return;
      setActivationsError(cleanError(error, '进行中接码加载失败'));
    }
  }, [deliverNewVerificationCode, focusedActivationId, heroSmsCall, standalone]);

  const loadRents = React.useCallback(async () => {
    setRentsError('');
    try {
      const res = (await heroSmsCall('listRents')) as { items?: HeroSmsRentOrder[] };
      if (!mountedRef.current) return;
      setRents(Array.isArray(res?.items) ? res.items : []);
    } catch (error) {
      if (!mountedRef.current) return;
      setRentsError(cleanError(error, '已租号码加载失败'));
    }
  }, [heroSmsCall]);

  const loadWorkspaceData = React.useCallback(async (forceCatalog = false) => {
    await Promise.all([
      refreshBalance(),
      loadCatalog(forceCatalog),
      loadActiveActivations(),
      loadRents(),
      loadHistory(false),
    ]);
  }, [refreshBalance, loadCatalog, loadActiveActivations, loadRents, loadHistory]);

  const loadConfig = React.useCallback(async () => {
    setConfigLoading(true);
    setConfigError('');
    try {
      const cfg = (await heroSmsCall('getConfig')) as HeroSmsConfig;
      if (!mountedRef.current) return;
      setConfig(cfg);
      setKeyDraft(cfg.apiKey || '');
      setBaseUrlDraft(cfg.baseUrl || '');
      if (cfg.baseUrl) setSetupRelayOpen(true);
      if (cfg.configured) {
        void loadWorkspaceData(false);
      } else {
        setBalance(null);
        setActivations([]);
        setFocusedActivationId(null);
        setRents([]);
      }
    } catch (error) {
      if (!mountedRef.current) return;
      setConfigError(cleanError(error, '无法读取 HeroSMS 配置'));
    } finally {
      if (mountedRef.current) setConfigLoading(false);
    }
  }, [heroSmsCall, loadWorkspaceData]);

  React.useEffect(() => {
    if (!expanded || initializedRef.current) return;
    initializedRef.current = true;
    void loadConfig();
  }, [expanded, loadConfig]);

  const orderedServices: readonly HeroSmsService[] = React.useMemo(
    () => buildCuratedServices(catalog?.services ?? [], config?.recentServices ?? []),
    [catalog?.services, config?.recentServices],
  );

  const filteredPlatforms: readonly HeroSmsService[] = React.useMemo(
    () => filterAndRankServices(orderedServices, serviceQuery),
    [orderedServices, serviceQuery],
  );

  const selectPlatform = React.useCallback((code: string) => {
    if (!code) return;
    if (code !== selectedService) {
      setPricesError('');
      setPricesTiersDegraded(false);
    }
    setServiceQuery('');
    setCountryQuery('');
    setShowAllCountries(false);
    setSelectedService(code);
  }, [selectedService]);

  const loadPricesForService = React.useCallback(async (serviceCode: string, force = false) => {
    if (!serviceCode) {
      priceEpochRef.current++;
      setPrices([]);
      setPricesService('');
      setPricesError('');
      setPricesTiersDegraded(false);
      setPricesLoading(false);
      return;
    }
    const epoch = ++priceEpochRef.current;
    setPricesLoading(true);
    setPricesError('');
    try {
      const payload: Record<string, unknown> = { service: serviceCode };
      if (force) payload.force = true;
      const res = (await heroSmsCall('getActivationPrices', payload)) as {
        items?: HeroSmsActivationPrice[];
        tiersDegraded?: boolean;
      };
      if (!mountedRef.current || priceEpochRef.current !== epoch) return;
      setPrices(Array.isArray(res?.items) ? res.items : []);
      setPricesService(serviceCode);
      setPricesTiersDegraded(Boolean(res?.tiersDegraded));
    } catch (error) {
      if (!mountedRef.current || priceEpochRef.current !== epoch) return;
      setPrices([]);
      setPricesService(serviceCode);
      setPricesTiersDegraded(false);
      setPricesError(cleanError(error, '无法加载国家报价'));
    } finally {
      if (mountedRef.current && priceEpochRef.current === epoch) setPricesLoading(false);
    }
  }, [heroSmsCall]);

  React.useEffect(() => {
    if (!expanded || !config?.configured || !selectedService) return;
    void loadPricesForService(selectedService);
  }, [expanded, config?.configured, selectedService, loadPricesForService]);

  // 购买弹窗打开期间若报价刷新（如限流冷却后点“刷新档位”），就地同步最新价格档位，无需关闭弹窗。
  React.useEffect(() => {
    if (!purchaseRow || !selectedService || pricesService !== selectedService) return;
    const refreshed = prices.find(item => item.countryId === purchaseRow.countryId);
    if (!refreshed) return;
    const normalized: HeroSmsActivationPrice = {
      ...refreshed,
      countryName: formatCountryName(refreshed.countryId, refreshed.countryName),
    };
    const prevTiers = purchaseRow.priceTiers ?? [];
    const nextTiers = normalized.priceTiers ?? [];
    const tiersChanged = prevTiers.length !== nextTiers.length
      || prevTiers.some((tier, idx) => (
        tier.price !== nextTiers[idx]?.price
        || tier.count !== nextTiers[idx]?.count
        || tier.priceRaw !== nextTiers[idx]?.priceRaw
      ));
    if (
      tiersChanged
      || normalized.price !== purchaseRow.price
      || normalized.count !== purchaseRow.count
      || normalized.retailPrice !== purchaseRow.retailPrice
    ) {
      setPurchaseRow(normalized);
    }
  }, [prices, pricesService, purchaseRow, selectedService]);

  // 国家列表悬停说明卡：与价格档位 / 运营商共用同一套侧边规格卡，清晰标明到达率与余量含义。
  React.useEffect(() => {
    if (purchaseRow !== null || tab !== 'activation' || !selectedService) {
      setHoveredCountryRow(null);
      hoveredCountryElRef.current = null;
    }
  }, [purchaseRow, selectedService, tab]);

  const updateCountryCardPosition = React.useCallback(() => {
    const rowEl = hoveredCountryElRef.current;
    const listEl = pricesScrollElRef.current;
    if (!rowEl || typeof rowEl.getBoundingClientRect !== 'function') return;
    const rowRect = rowEl.getBoundingClientRect();
    const listRect = listEl?.getBoundingClientRect?.() ?? rowRect;
    if (!rowRect || (rowRect.width === 0 && rowRect.height === 0)) {
      setCountryCardPos(prev => (prev.positioned ? { side: 'right', left: 0, top: 0, positioned: false } : prev));
      return;
    }
    const vw = typeof window !== 'undefined' ? window.innerWidth : 0;
    const vh = typeof window !== 'undefined' ? window.innerHeight : 0;
    const cardW = TIER_SPEC_CARD_WIDTH;
    const gap = TIER_SPEC_CARD_GAP;
    const pad = TIER_VIEWPORT_PADDING;
    const rightSpace = vw - listRect.right - pad;
    const leftSpace = listRect.left - pad;
    const cardNeed = cardW + gap;
    const cardH = countryCardRef.current?.offsetHeight || 72;

    let side: 'right' | 'left' = 'right';
    let left = 0;
    let top = 0;

    if (vw === 0 || rightSpace >= cardNeed || leftSpace >= cardNeed) {
      side = vw === 0 || rightSpace >= cardNeed ? 'right' : 'left';
      const rawLeft = side === 'right'
        ? listRect.right + gap
        : listRect.left - gap - cardW;
      left = vw > 0
        ? Math.round(Math.max(pad, Math.min(rawLeft, vw - cardW - pad)))
        : Math.round(rawLeft);
      const targetTop = rowRect.top + (rowRect.height - cardH) / 2;
      const minTop = Math.max(TIER_TITLEBAR_SAFE_TOP, listRect.top);
      const maxTop = vh > 0 ? Math.max(minTop, vh - cardH - pad) : targetTop;
      top = Math.round(Math.max(minTop, Math.min(targetTop, maxTop)));
    } else {
      side = 'right';
      left = Math.round(Math.max(pad, Math.min(rowRect.right - cardW, vw - cardW - pad)));
      const belowTop = rowRect.bottom + 4;
      const aboveTop = rowRect.top - cardH - 4;
      top = Math.round(belowTop + cardH + pad <= vh ? belowTop : Math.max(TIER_TITLEBAR_SAFE_TOP, aboveTop));
    }

    setCountryCardPos(prev => (
      prev.side === side && prev.left === left && prev.top === top && prev.positioned
        ? prev
        : { side, left, top, positioned: true }
    ));
  }, []);

  React.useLayoutEffect(() => {
    if (!hoveredCountryRow) return undefined;
    updateCountryCardPosition();
    let frame = 0;
    if (typeof requestAnimationFrame === 'function') {
      frame = requestAnimationFrame(updateCountryCardPosition);
    }
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(updateCountryCardPosition) : null;
    if (countryCardRef.current && ro) ro.observe(countryCardRef.current);
    window.addEventListener('resize', updateCountryCardPosition);
    return () => {
      if (frame && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame);
      ro?.disconnect();
      window.removeEventListener('resize', updateCountryCardPosition);
    };
  }, [hoveredCountryRow, updateCountryCardPosition]);

  // 购买弹窗切到 20 分钟短租时，异步拉取该国家实时的有库存运营商及官方到达率，默认选中到达率最高项。
  React.useEffect(() => {
    if (!purchaseRow || !selectedService || purchaseDuration !== '20m') {
      operatorEpochRef.current++;
      setPurchaseOperatorsLoading(false);
      return;
    }
    const cacheKey = `${selectedService}:${purchaseRow.countryId}:${purchaseVerification}`;
    const cached = operatorOffersCacheRef.current.get(cacheKey);
    if (cached && Date.now() - cached.fetchedAt < 30_000) {
      setPurchaseOperatorOffers(cached.offers);
      setPurchaseOperatorsState('v1');
      setPurchaseOperatorsLoading(false);
      setPurchaseOperator(prev => {
        if (!userPickedOperatorRef.current) return cached.recommended;
        return cached.offers.some(o => o.code === prev) ? prev : cached.recommended;
      });
      return;
    }
    const epoch = ++operatorEpochRef.current;
    setPurchaseOperatorsLoading(true);
    setPurchaseOperatorsState(prev => (prev === 'legacy' ? 'legacy' : 'loading'));
    void (async () => {
      try {
        const payload: Record<string, unknown> = {
          country: purchaseRow.countryId,
          service: selectedService,
        };
        if (purchaseVerification !== '0') {
          payload.verification = Number(purchaseVerification);
        }
        const res = (await heroSmsCall('getOperators', payload)) as {
          operatorOffers?: HeroSmsOperatorOffer[];
          recommendedOperator?: string;
        };
        if (!mountedRef.current || operatorEpochRef.current !== epoch) return;
        if (!Array.isArray(res?.operatorOffers)) {
          setPurchaseOperatorOffers([]);
          setPurchaseOperatorsState('legacy');
          if (!userPickedOperatorRef.current) setPurchaseOperator('any');
          return;
        }
        const rawIncoming = res.operatorOffers.filter(
          o => o && typeof o.code === 'string' && o.code.trim() && o.count > 0,
        );
        const currentRow = purchaseRowRef.current;
        const incoming = rawIncoming.length > 0 && !rawIncoming.some(o => o.code === 'any') && currentRow
          ? [
            ...rawIncoming,
            {
              code: 'any',
              count: currentRow.count,
              price: currentRow.price,
              retailPrice: currentRow.retailPrice,
              rate: null,
            },
          ]
          : rawIncoming;
        const recommended = incoming.length > 0
          ? ((typeof res?.recommendedOperator === 'string' && incoming.some(o => o.code === res.recommendedOperator))
            ? res.recommendedOperator
            : incoming[0]!.code)
          : 'any';
        operatorOffersCacheRef.current.set(cacheKey, {
          offers: incoming,
          recommended,
          fetchedAt: Date.now(),
        });
        setPurchaseOperatorOffers(incoming);
        setPurchaseOperatorsState('v1');
        setPurchaseOperator(prev => {
          if (!userPickedOperatorRef.current) return recommended;
          return incoming.some(o => o.code === prev) ? prev : recommended;
        });
      } catch {
        // 运营商明细拉取失败不阻断购买，降级显示任意运营商。
        if (mountedRef.current && operatorEpochRef.current === epoch) {
          setPurchaseOperatorOffers([]);
          setPurchaseOperatorsState('v1');
          if (!userPickedOperatorRef.current) setPurchaseOperator('any');
        }
      } finally {
        if (mountedRef.current && operatorEpochRef.current === epoch) {
          setPurchaseOperatorsLoading(false);
        }
      }
    })();
  }, [heroSmsCall, purchaseDuration, purchaseRow?.countryId, purchaseVerification, selectedService]);

  // 购买弹窗切到包时租号时长时，实时查询对应国家与业务的租用报价。
  React.useEffect(() => {
    if (!purchaseRow || purchaseDuration === '20m') {
      rentCatalogEpochRef.current++;
      setPurchaseRentOffer(null);
      setPurchaseRentError('');
      setPurchaseRentLoading(false);
      return;
    }
    const epoch = ++rentCatalogEpochRef.current;
    setPurchaseRentLoading(true);
    setPurchaseRentError('');
    setPurchaseRentOffer(null);
    void (async () => {
      try {
        const res = (await heroSmsCall('getRentCatalog', {
          time: Number(purchaseDuration) || 24,
          country: purchaseRow.countryId,
        })) as HeroSmsRentCatalog;
        if (!mountedRef.current || rentCatalogEpochRef.current !== epoch) return;
        const available = (res?.services ?? []).filter(s => s.quant > 0);
        const matched = available.find(s => s.code === selectedService)
          ?? available.find(s => s.code === 'full')
          ?? null;
        if (!matched) {
          setPurchaseRentError('该国家暂不支持当前时长的号码租用');
        } else {
          setPurchaseRentOffer({ code: matched.code, name: matched.name, cost: matched.cost });
        }
      } catch (error) {
        if (!mountedRef.current || rentCatalogEpochRef.current !== epoch) return;
        setPurchaseRentError(cleanError(error, '无法加载租号报价'));
      } finally {
        if (mountedRef.current && rentCatalogEpochRef.current === epoch) {
          setPurchaseRentLoading(false);
        }
      }
    })();
  }, [heroSmsCall, purchaseDuration, purchaseRow, selectedService]);

  const hasWaitingActivations = activations.some(order => !order.code && (!standalone || order.isMine !== false || order.id === focusedActivationId));
  const hasLiveMultiSmsOrder = activations.some(order => order.id === focusedActivationId && order.canRetry);
  const hasPollableActivations = hasWaitingActivations || hasLiveMultiSmsOrder;
  const hasTimedOrders = activations.some(order => !order.code) || rents.length > 0;
  React.useEffect(() => {
    if (!active || !expanded || !hasTimedOrders) return;
    let timer: ReturnType<typeof setInterval> | null = null;
    const sync = () => {
      if (document.visibilityState === 'hidden') {
        if (timer) { clearInterval(timer); timer = null; }
        return;
      }
      setNowMs(Date.now());
      if (!timer) timer = setInterval(() => setNowMs(Date.now()), 1000);
    };
    sync();
    document.addEventListener('visibilitychange', sync);
    return () => {
      document.removeEventListener('visibilitychange', sync);
      if (timer) clearInterval(timer);
    };
  }, [active, expanded, hasTimedOrders]);

  React.useEffect(() => {
    setCodeDetailsOpen(false);
  }, [focusedActivationId]);

  const pollSingleActivation = React.useCallback(async (id: string, forceReceive = false) => {
    try {
      const payload: Record<string, unknown> = { id };
      if (forceReceive) payload.forceReceive = true;
      const res = (await heroSmsCall('pollActivation', payload)) as HeroSmsPollResult;
      if (!mountedRef.current) return;
      const previous = activationsRef.current.find(item => item.id === id);
      const priorCodes = previous?.codes ?? (previous?.code ? [previous.code] : []);
      const incomingList = Array.isArray(res.codes) && res.codes.length > 0
        ? res.codes
        : (res.code ? [res.code] : []);
      const freshCodes = incomingList.filter(c => c && !priorCodes.includes(c));
      if (res.status === 'canceled') {
        setActivations(prev => prev.filter(item => item.id !== id));
        setFocusedActivationId(cur => (cur === id ? null : cur));
        void loadHistory(false);
        void refreshBalance();
      } else if (res.status === 'finished' && incomingList.length === 0 && priorCodes.length === 0) {
        setActivations(prev => prev.filter(item => item.id !== id));
        setFocusedActivationId(cur => (cur === id ? null : cur));
        void loadHistory(false);
      } else {
        setActivations(prev => prev.map(item => {
          if (item.id !== id) return item;
          const mergedCodes = [...item.codes];
          for (const c of incomingList) {
            if (c && !mergedCodes.includes(c)) mergedCodes.push(c);
          }
          const nextCode = mergedCodes.at(-1) ?? item.code;
          const mergedTexts = [...(item.smsTexts ?? (item.smsText ? [item.smsText] : []))];
          const incomingText = typeof res.smsText === 'string' ? res.smsText.trim() : '';
          if (incomingText && !mergedTexts.includes(incomingText)) {
            mergedTexts.push(incomingText);
          }
          const nextReceivedAt = freshCodes.length > 0
            ? (res.dateTime || new Date().toISOString())
            : (item.receivedAt ?? (nextCode ? (res.dateTime || new Date().toISOString()) : null));
          return {
            ...item,
            status: nextCode ? 'received' : res.status,
            code: nextCode,
            smsText: incomingText || item.smsText,
            smsTexts: mergedTexts.length > 0 ? mergedTexts : item.smsTexts,
            receivedAt: nextReceivedAt,
            codes: mergedCodes,
          };
        }));
        if (freshCodes.length > 0) {
          let seenSet = seenActivationCodesRef.current.get(id);
          if (!seenSet) {
            seenSet = new Set(priorCodes.filter(Boolean));
            seenActivationCodesRef.current.set(id, seenSet);
          }
          const unseenCodes = freshCodes.filter(c => !seenSet!.has(c));
          for (const c of freshCodes) seenSet.add(c);
          const newest = freshCodes.at(-1)!;
          if (unseenCodes.length > 0) {
            deliverNewVerificationCode({
              code: unseenCodes.at(-1)!,
              serviceName: previous ? (formatServiceName(previous.service, previous.serviceName) || 'HeroSMS') : 'HeroSMS',
              phone: previous ? formatPhone(previous.phone, previous.countryId).display : '',
            });
          }
          void loadHistory(false);
          // 若当前号码支持多条短信，后台静默发送 status=3 让平台继续放行后续短信，无需用户手动点击。
          const allowAutoRetry = !standalone || previous?.isMine !== false || id === focusedActivationId;
          if (allowAutoRetry && (previous?.canRetry ?? true) && armedRetryCodeRef.current.get(id) !== newest) {
            armedRetryCodeRef.current.set(id, newest);
            void heroSmsCall('setActivationStatus', { id, status: 3 }).catch(() => {});
          }
        }
      }
    } catch {
      // 后台自动轮询静默重试
    }
  }, [deliverNewVerificationCode, focusedActivationId, heroSmsCall, loadHistory, refreshBalance, standalone]);

  React.useEffect(() => {
    if (!active || !expanded || !config?.configured || !hasPollableActivations) return;
    let inFlight = false;
    const timer = setInterval(() => {
      if (inFlight || !mountedRef.current) return;
      const targets = activationsRef.current.filter(
        order => (!order.code && (!standalone || order.isMine !== false || order.id === focusedActivationId))
          || (order.id === focusedActivationId && order.canRetry),
      );
      if (!targets.length) return;
      inFlight = true;
      void Promise.all(targets.map(order => pollSingleActivation(order.id)))
        .finally(() => { inFlight = false; });
    }, 2200);
    return () => clearInterval(timer);
  }, [active, expanded, config?.configured, focusedActivationId, hasPollableActivations, pollSingleActivation, standalone]);

  const fetchExtendQuote = React.useCallback(async (id: string, hoursStr: string) => {
    const epoch = ++extendQuoteEpochRef.current;
    setExtendQuoteLoading(true);
    setExtendQuoteError('');
    setExtendQuote(null);
    try {
      const res = (await heroSmsCall('continueRentInfo', { id, hours: Number(hoursStr) || 24 })) as {
        price?: number | null;
        currency?: string | null;
      };
      if (!mountedRef.current || extendQuoteEpochRef.current !== epoch) return;
      setExtendQuote({ price: res?.price ?? null, currency: res?.currency ?? null });
    } catch (error) {
      if (!mountedRef.current || extendQuoteEpochRef.current !== epoch) return;
      setExtendQuoteError(cleanError(error, '无法获取续租报价'));
    } finally {
      if (mountedRef.current && extendQuoteEpochRef.current === epoch) setExtendQuoteLoading(false);
    }
  }, [heroSmsCall]);

  React.useEffect(() => {
    if (!extendRentId) return;
    void fetchExtendQuote(extendRentId, extendHours);
  }, [extendRentId, extendHours, fetchExtendQuote]);

  // ---------- 操作 ----------

  const focusedActivation = React.useMemo(
    () => (focusedActivationId ? activations.find(item => item.id === focusedActivationId) ?? null : null),
    [activations, focusedActivationId],
  );

  // 左上角唯一返回：接码详情 -> 选号列表（或选平台）；选国家 -> 选平台；选平台/其他页签 -> 工具首页。
  const handleTopBack = React.useCallback(() => {
    if (tab === 'activation' && focusedActivation) {
      if (focusedActivation.code || focusedActivation.codes.length > 0) {
        if (!standalone || focusedActivation.isMine !== false) {
          autoFinishReceivedOrder(focusedActivation.id);
        }
        setActivations(prev => prev.filter(item => item.id !== focusedActivation.id));
      }
      setFocusedActivationId(null);
      void loadHistory(false);
      return;
    }
    if (tab === 'activation' && selectedService) {
      priceEpochRef.current++;
      setSelectedService('');
      setCountryQuery('');
      setShowAllCountries(false);
      setPricesError('');
      setPricesLoading(false);
      return;
    }
    if (standalone) return;
    for (const item of activationsRef.current) {
      if (item.code || item.codes.length > 0) autoFinishReceivedOrder(item.id);
    }
    setActivations(prev => prev.filter(item => !item.code && item.codes.length === 0));
    setFocusedActivationId(null);
    setExpanded(false);
  }, [autoFinishReceivedOrder, focusedActivation, loadHistory, selectedService, setExpanded, standalone, tab]);

  const handleSaveConfig = React.useCallback(async (event?: React.FormEvent) => {
    event?.preventDefault();
    if (savingConfig) return;
    const trimmedKey = keyDraft.trim();
    if (!trimmedKey) {
      showToast('请输入 HeroSMS API 密钥', 'error');
      return;
    }
    setSavingConfig(true);
    setConfigError('');
    try {
      const saved = (await heroSmsCall('saveConfig', {
        apiKey: trimmedKey,
        baseUrl: baseUrlDraft.trim(),
        defaultMaxPrice: config?.defaultMaxPrice ?? null,
      })) as HeroSmsConfig;
      if (!mountedRef.current) return;
      setConfig(saved);
      setKeyDraft(saved.apiKey);
      setBaseUrlDraft(saved.baseUrl);
      setSettingsOpen(false);
      showToast('已连接 HeroSMS', 'success');
      setSavingConfig(false);
      void loadWorkspaceData(true);
    } catch (error) {
      if (!mountedRef.current) return;
      const msg = cleanError(error, '连接失败');
      setConfigError(msg);
      showToast(msg, 'error');
      setSavingConfig(false);
    }
  }, [baseUrlDraft, config?.defaultMaxPrice, heroSmsCall, keyDraft, loadWorkspaceData, savingConfig]);

  const handleClearKey = React.useCallback(async () => {
    if (clearingKey) return;
    const ok = await confirm({
      title: '退出当前 HeroSMS 账号？',
      body: '将移除本机保存的个人 API 密钥，历史记录会保留在本机。',
      confirmText: '退出账号',
      tone: 'danger',
    });
    if (!ok || !mountedRef.current) return;
    setClearingKey(true);
    try {
      const saved = (await heroSmsCall('clearKey')) as HeroSmsConfig;
      if (!mountedRef.current) return;
      setConfig(saved);
      setKeyDraft('');
      setSettingsOpen(false);
      setBalance(null);
      setBalanceError('');
      setActivations([]);
      setFocusedActivationId(null);
      setRents([]);
      seenActivationCodesRef.current.clear();
      activationsSeededRef.current = false;
      seenRentMessageIdsRef.current.clear();
      seededRentInboxIdsRef.current.clear();
      setSelectedService('');
      setServiceQuery('');
      setPrices([]);
      setPricesService('');
      setPricesTiersDegraded(false);
      setPurchaseRow(null);
      showToast('已退出账号', 'success');
    } catch (error) {
      if (mountedRef.current) showToast(cleanError(error, '操作失败'), 'error');
    } finally {
      if (mountedRef.current) setClearingKey(false);
    }
  }, [clearingKey, confirm, heroSmsCall]);

  const selectedOperatorOffer = React.useMemo<HeroSmsOperatorOffer | null>(() => {
    if (purchaseDuration !== '20m' || purchaseOperatorOffers.length === 0) return null;
    return purchaseOperatorOffers.find(item => item.code === purchaseOperator) ?? null;
  }, [purchaseDuration, purchaseOperator, purchaseOperatorOffers]);

  const showOperatorPicker = purchaseDuration === '20m'
    && (purchaseOperatorOffers.length > 1
      || (purchaseOperatorOffers.length === 1 && purchaseOperatorOffers[0]!.code !== 'any'));

  // 价格档位优先排布 1 美元以内的高质量号池（从高到低），超出 1 美元的高价档位收拢到底部按升序排列。
  const purchaseTiers = React.useMemo<readonly HeroSmsPriceTier[]>(() => {
    const raw = selectedOperatorOffer?.priceTiers?.length
      ? selectedOperatorOffer.priceTiers
      : (purchaseRow?.priceTiers ?? []);
    if (!raw.length) return [];
    const valid = raw.filter(t => Number.isFinite(t.price) && t.price > 0 && t.count > 0);
    const inBudget = valid.filter(t => t.price <= 1.0).sort((a, b) => b.price - a.price);
    const aboveBudget = valid.filter(t => t.price > 1.0).sort((a, b) => a.price - b.price);
    return [...inBudget, ...aboveBudget];
  }, [purchaseRow, selectedOperatorOffer]);

  React.useEffect(() => {
    if (purchaseTierKey === 'default') return;
    if (!purchaseTiers.some(t => tierOptionKey(t) === purchaseTierKey)) {
      setPurchaseTierKey('default');
    }
  }, [purchaseTierKey, purchaseTiers]);

  const selectedPurchaseTier = React.useMemo<HeroSmsPriceTier | null>(() => {
    if (purchaseDuration !== '20m' || purchaseTierKey === 'default') return null;
    return purchaseTiers.find(t => tierOptionKey(t) === purchaseTierKey) ?? null;
  }, [purchaseDuration, purchaseTierKey, purchaseTiers]);

  const openPurchaseDialog = React.useCallback((row: HeroSmsActivationPrice) => {
    if (!selectedService || submittingPurchase) return;
    userPickedOperatorRef.current = false;
    setHoveredCountryRow(null);
    hoveredCountryElRef.current = null;
    setPurchaseVerification('0');
    setPurchaseDuration('20m');
    const cached = operatorOffersCacheRef.current.get(`${selectedService}:${row.countryId}:0`);
    if (cached && Date.now() - cached.fetchedAt < 30_000) {
      setPurchaseOperatorOffers(cached.offers);
      setPurchaseOperator(cached.recommended);
      setPurchaseOperatorsState('v1');
      setPurchaseOperatorsLoading(false);
    } else {
      setPurchaseOperatorOffers([]);
      setPurchaseOperator('any');
      setPurchaseOperatorsState('loading');
      setPurchaseOperatorsLoading(true);
    }
    setPurchaseTierKey('default');
    setPurchaseRentOffer(null);
    setPurchaseRentError('');
    setPurchaseRow(row);
  }, [selectedService, submittingPurchase]);

  const handleSubmitPurchase = React.useCallback(async () => {
    if (!purchaseRow || !selectedService || submittingPurchase) return;
    if (purchaseDuration !== '20m' && !purchaseRentOffer) return;

    setSubmittingPurchase(true);
    setOrderingCountry(purchaseRow.countryId);
    try {
      if (purchaseDuration === '20m') {
        const effectiveOperator = showOperatorPicker ? purchaseOperator : 'any';
        const payload: Record<string, unknown> = {
          service: selectedService,
          country: purchaseRow.countryId,
        };
        if (effectiveOperator && effectiveOperator !== 'any') {
          payload.operator = effectiveOperator;
        }
        if (purchaseVerification !== '0') {
          payload.verification = Number(purchaseVerification);
        }
        if (selectedPurchaseTier) {
          payload.maxPrice = selectedPurchaseTier.price;
          if (selectedPurchaseTier.priceRaw) {
            payload.maxPriceRaw = selectedPurchaseTier.priceRaw;
          }
          payload.fixedPrice = true;
        }
        const order = (await heroSmsCall('requestNumber', payload)) as HeroSmsActivationOrder;
        if (!mountedRef.current) return;
        lastPurchaseSpecRef.current = {
          service: selectedService,
          countryId: purchaseRow.countryId,
          operator: effectiveOperator || 'any',
          maxPrice: selectedPurchaseTier?.price,
          maxPriceRaw: selectedPurchaseTier?.priceRaw,
          fixedPrice: selectedPurchaseTier ? true : undefined,
          verification: purchaseVerification,
        };
        activationsSeededRef.current = true;
        seenActivationCodesRef.current.set(
          order.id,
          new Set((order.codes.length > 0 ? order.codes : (order.code ? [order.code] : [])).filter(Boolean)),
        );
        setPurchaseRow(null);
        setActivations(prev => [order, ...prev.filter(item => item.id !== order.id && !item.code)]);
        setFocusedActivationId(order.id);
        setConfig(prev => prev ? {
          ...prev,
          recentServices: [selectedService, ...prev.recentServices.filter(s => s !== selectedService)].slice(0, 12),
        } : prev);
        void refreshBalance();
        void loadHistory(false);
      } else {
        const offer = purchaseRentOffer!;
        const order = (await heroSmsCall('rentNumber', {
          service: offer.code,
          country: purchaseRow.countryId,
          time: Number(purchaseDuration) || 24,
          operator: 'any',
          cost: offer.cost,
        })) as HeroSmsRentOrder;
        if (!mountedRef.current) return;
        seenRentMessageIdsRef.current.set(order.id, new Set());
        seededRentInboxIdsRef.current.add(order.id);
        setPurchaseRow(null);
        setRents(prev => [order, ...prev.filter(item => item.id !== order.id)]);
        setOpenInboxId(order.id);
        setTab('rent');
        void refreshBalance();
        void loadHistory(false);
      }
    } catch (error) {
      if (mountedRef.current) {
        const msg = cleanError(error, purchaseDuration === '20m' ? '取号失败' : '租号失败');
        if (purchaseDuration === '20m' && /暂时无号|NO_NUMBERS/iu.test(msg)) {
          operatorOffersCacheRef.current.delete(`${selectedService}:${purchaseRow.countryId}:${purchaseVerification}`);
          if (selectedPurchaseTier) {
            showToast('该价位档暂时无号，可切换相邻档位后重试', 'error');
          } else if (showOperatorPicker && purchaseOperator !== 'any') {
            showToast('该运营商暂时无号', 'error', 'herosms-op-no-numbers', {
              actionProps: {
                type: 'button',
                children: '改任意运营商',
                onClick: () => {
                  userPickedOperatorRef.current = true;
                  setPurchaseOperator('any');
                  setPurchaseTierKey('default');
                },
              },
            });
          } else {
            showToast(msg, 'error');
            if (purchaseVerification === '0') {
              setPurchaseRow(null);
              void loadPricesForService(selectedService, true);
            }
          }
        } else {
          showToast(msg, 'error');
        }
      }
    } finally {
      if (mountedRef.current) {
        setSubmittingPurchase(false);
        setOrderingCountry(null);
      }
    }
  }, [
    heroSmsCall,
    loadHistory,
    loadPricesForService,
    purchaseDuration,
    purchaseOperator,
    purchaseRentOffer,
    purchaseRow,
    purchaseVerification,
    refreshBalance,
    selectedPurchaseTier,
    selectedService,
    showOperatorPicker,
    submittingPurchase,
  ]);

  const handleRetryActivation = React.useCallback(async (order: HeroSmsActivationOrder) => {
    if (busyActivationId || !order.countryId || !order.service) return;
    if (standalone && order.isMine === false) {
      const formatted = formatPhone(order.phone, order.countryId).display;
      const ok = await confirm({
        title: '取消其他浏览器的接码订单？',
        body: `号码 ${formatted} 不是由当前浏览器下单，可能正被同事等待收码。确认取消并重新取号吗？`,
        confirmText: '取消并换号',
        tone: 'danger',
      });
      if (!ok || !mountedRef.current) return;
    }
    setBusyActivationId(order.id);
    try {
      await heroSmsCall('setActivationStatus', { id: order.id, status: 8 });
      if (!mountedRef.current) return;
      setActivations(prev => prev.filter(item => item.id !== order.id));
    } catch (error) {
      if (mountedRef.current) {
        showToast(cleanError(error, '取消失败'), 'error');
        setBusyActivationId('');
      }
      return;
    }

    const spec = lastPurchaseSpecRef.current;
    const matchesSpec = Boolean(spec && spec.service === order.service && spec.countryId === order.countryId);
    const payload: Record<string, unknown> = {
      service: order.service,
      country: order.countryId,
    };
    const nextOp = matchesSpec ? spec!.operator : (order.operator || 'any');
    if (nextOp && nextOp !== 'any') payload.operator = nextOp;
    if (matchesSpec && spec!.verification !== '0') payload.verification = Number(spec!.verification);
    if (matchesSpec && spec!.maxPrice) {
      payload.maxPrice = spec!.maxPrice;
      if (spec!.maxPriceRaw) payload.maxPriceRaw = spec!.maxPriceRaw;
      if (spec!.fixedPrice) payload.fixedPrice = true;
    }

    try {
      const fresh = (await heroSmsCall('requestNumber', payload)) as HeroSmsActivationOrder;
      if (!mountedRef.current) return;
      activationsSeededRef.current = true;
      seenActivationCodesRef.current.set(
        fresh.id,
        new Set((fresh.codes.length > 0 ? fresh.codes : (fresh.code ? [fresh.code] : [])).filter(Boolean)),
      );
      setActivations(prev => [fresh, ...prev.filter(item => item.id !== fresh.id && !item.code)]);
      setFocusedActivationId(fresh.id);
      showToast('已取消旧号并重新取号', 'success');
      void refreshBalance();
      void loadHistory(false);
    } catch (error) {
      if (mountedRef.current) {
        setFocusedActivationId(null);
        setSelectedService(order.service);
        showToast(cleanError(error, '重新取号失败，已退回原订单费用'), 'error');
        void refreshBalance();
        void loadHistory(false);
      }
    } finally {
      if (mountedRef.current) setBusyActivationId('');
    }
  }, [busyActivationId, confirm, heroSmsCall, loadHistory, refreshBalance, standalone]);

  const handleCancelActivationById = React.useCallback(async (orderId: string) => {
    if (busyActivationId) return;
    if (standalone) {
      const target = activationsRef.current.find(item => item.id === orderId);
      if (target?.isMine === false) {
        const formatted = formatPhone(target.phone, target.countryId).display;
        const ok = await confirm({
          title: '取消其他浏览器的接码订单？',
          body: `号码 ${formatted} 不是由当前浏览器下单，可能正被同事等待收码。确认取消并退款吗？`,
          confirmText: '取消并退款',
          tone: 'danger',
        });
        if (!ok || !mountedRef.current) return;
      }
    }
    setBusyActivationId(orderId);
    try {
      await heroSmsCall('setActivationStatus', { id: orderId, status: 8 });
      if (!mountedRef.current) return;
      setActivations(prev => prev.filter(item => item.id !== orderId));
      setFocusedActivationId(cur => (cur === orderId ? null : cur));
      showToast('已取消并退回费用', 'success');
      void refreshBalance();
      void loadHistory(false);
    } catch (error) {
      if (mountedRef.current) showToast(cleanError(error, '取消失败'), 'error');
    } finally {
      if (mountedRef.current) setBusyActivationId('');
    }
  }, [busyActivationId, confirm, heroSmsCall, loadHistory, refreshBalance, standalone]);

  const handleFinishActivation = React.useCallback(async (orderId: string) => {
    if (busyActivationId) return;
    if (standalone) {
      const target = activationsRef.current.find(item => item.id === orderId);
      if (target?.isMine === false) {
        const formatted = formatPhone(target.phone, target.countryId).display;
        const ok = await confirm({
          title: '释放其他浏览器的接码订单？',
          body: `号码 ${formatted} 不是由当前浏览器下单，释放后无法继续接收后续短信。确认释放吗？`,
          confirmText: '释放号码',
          tone: 'danger',
        });
        if (!ok || !mountedRef.current) return;
      }
    }
    setBusyActivationId(orderId);
    autoFinishedIdsRef.current.add(orderId);
    try {
      await heroSmsCall('setActivationStatus', { id: orderId, status: 6 });
      if (!mountedRef.current) return;
      setActivations(prev => prev.filter(item => item.id !== orderId));
      setFocusedActivationId(cur => (cur === orderId ? null : cur));
      void loadHistory(false);
    } catch (error) {
      autoFinishedIdsRef.current.delete(orderId);
      if (mountedRef.current) showToast(cleanError(error, '释放号码失败'), 'error');
    } finally {
      if (mountedRef.current) setBusyActivationId('');
    }
  }, [busyActivationId, confirm, heroSmsCall, loadHistory, standalone]);

  const loadRentInbox = React.useCallback(async (id: string, silent = false) => {
    const epoch = silent ? inboxEpochRef.current : ++inboxEpochRef.current;
    if (!silent) {
      setLoadingInboxId(id);
      setInboxErrors(prev => ({ ...prev, [id]: '' }));
    }
    try {
      const res = (await heroSmsCall('getRentStatus', { id })) as HeroSmsRentStatus;
      if (!mountedRef.current || (!silent && inboxEpochRef.current !== epoch)) return;
      const messages = Array.isArray(res?.messages) ? res.messages : [];
      const messageKey = (m: HeroSmsRentStatus['messages'][number]) => m.id || `${m.date}:${m.extractedCode ?? m.text}`;
      if (!seededRentInboxIdsRef.current.has(id)) {
        seededRentInboxIdsRef.current.add(id);
        seenRentMessageIdsRef.current.set(id, new Set(messages.map(messageKey)));
      } else {
        let seenSet = seenRentMessageIdsRef.current.get(id);
        if (!seenSet) {
          seenSet = new Set();
          seenRentMessageIdsRef.current.set(id, seenSet);
        }
        const newlyArrived = messages.filter(m => !seenSet!.has(messageKey(m)));
        for (const m of newlyArrived) seenSet.add(messageKey(m));
        const newestWithCode = newlyArrived.find(m => Boolean(m.extractedCode));
        if (newestWithCode?.extractedCode) {
          const rent = rentsRef.current.find(r => r.id === id);
          const eligibleNotify = !standalone || rent?.isMine !== false;
          if (eligibleNotify) {
            deliverNewVerificationCode({
              code: newestWithCode.extractedCode,
              serviceName: newestWithCode.phoneFrom
                || (rent ? (formatServiceName(rent.service, rent.serviceName) || 'HeroSMS') : 'HeroSMS'),
              phone: rent ? formatPhone(rent.phone, rent.countryId).display : '',
            });
          }
        }
      }
      setRentInboxes(prev => ({ ...prev, [id]: res }));
      if (res.status === 'finished' || res.status === 'canceled') {
        setRents(prev => prev.filter(item => item.id !== id));
        void loadHistory(false);
      }
    } catch (error) {
      if (!mountedRef.current || silent || inboxEpochRef.current !== epoch) return;
      setInboxErrors(prev => ({ ...prev, [id]: cleanError(error, '读取短信失败') }));
    } finally {
      if (!silent && mountedRef.current && inboxEpochRef.current === epoch) {
        setLoadingInboxId(cur => (cur === id ? '' : cur));
      }
    }
  }, [deliverNewVerificationCode, heroSmsCall, loadHistory, standalone]);

  React.useEffect(() => {
    if (!active || !expanded || !config?.configured || tab !== 'rent' || !openInboxId) return;
    let inFlight = false;
    const timer = setInterval(() => {
      if (inFlight || !mountedRef.current) return;
      inFlight = true;
      void loadRentInbox(openInboxId, true).finally(() => { inFlight = false; });
    }, 5000);
    return () => clearInterval(timer);
  }, [active, expanded, config?.configured, tab, openInboxId, loadRentInbox]);

  const toggleInbox = React.useCallback((id: string) => {
    setOpenInboxId(prev => {
      const next = prev === id ? '' : id;
      if (next) void loadRentInbox(next);
      return next;
    });
  }, [loadRentInbox]);

  const handleContinueRent = React.useCallback(async (rent: HeroSmsRentOrder) => {
    if (extendingRent) return;
    setExtendingRent(true);
    try {
      const res = (await heroSmsCall('continueRentNumber', {
        id: rent.id,
        time: Number(extendHours) || 24,
      })) as { endDate?: string };
      if (!mountedRef.current) return;
      if (res?.endDate) {
        setRents(prev => prev.map(item => (item.id === rent.id ? { ...item, endDate: res.endDate! } : item)));
      }
      setExtendRentId('');
      showToast('已续期', 'success');
      void refreshBalance();
      void loadHistory(false);
    } catch (error) {
      if (mountedRef.current) showToast(cleanError(error, '续租失败'), 'error');
    } finally {
      if (mountedRef.current) setExtendingRent(false);
    }
  }, [extendHours, extendingRent, heroSmsCall, loadHistory, refreshBalance]);

  const handleRentStatusAction = React.useCallback(async (rent: HeroSmsRentOrder, status: 1 | 2) => {
    if (busyRentId) return;
    const isCancel = status === 2;
    const formatted = formatPhone(rent.phone, rent.countryId).display;
    const otherBrowserNote = standalone && rent.isMine === false ? '该租号不是由当前浏览器下单，操作前请确认没有同事正在使用。' : '';
    const ok = await confirm({
      title: isCancel ? '取消租号并退款？' : '结束租号？',
      body: isCancel
        ? `${otherBrowserNote}取消号码 ${formatted} 并申请退款（仅支持租用 20 分钟内且未收到短信的号码）。`
        : `${otherBrowserNote}提前结束 ${formatted}，结束后无法继续收码。`,
      confirmText: isCancel ? '取消并退款' : '结束租号',
      tone: 'danger',
    });
    if (!ok || !mountedRef.current) return;

    setBusyRentId(rent.id);
    try {
      await heroSmsCall('setRentStatus', { id: rent.id, status });
      if (!mountedRef.current) return;
      setRents(prev => prev.filter(item => item.id !== rent.id));
      if (openInboxId === rent.id) setOpenInboxId('');
      if (extendRentId === rent.id) setExtendRentId('');
      if (isCancel) void refreshBalance();
      void loadHistory(false);
    } catch (error) {
      if (mountedRef.current) showToast(cleanError(error, isCancel ? '取消失败' : '结束失败'), 'error');
    } finally {
      if (mountedRef.current) setBusyRentId('');
    }
  }, [busyRentId, confirm, extendRentId, heroSmsCall, loadHistory, openInboxId, refreshBalance, standalone]);

  const openDocs = React.useCallback(() => {
    void heroSmsCall('openDocs').catch(error => {
      showToast(cleanError(error, '无法打开页面'), 'error');
    });
  }, [heroSmsCall]);

  // ---------- 派生列表 ----------

  const selectedServiceName = React.useMemo(() => {
    if (!selectedService) return '';
    return orderedServices.find(s => s.code === selectedService)?.name ?? formatServiceName(selectedService);
  }, [orderedServices, selectedService]);

  const { primaryPrices, extraPrices, hasSearchQuery } = React.useMemo(() => {
    const comparePrices = (a: HeroSmsActivationPrice, b: HeroSmsActivationPrice): number => {
      switch (countrySort) {
        case 'recommended': {
          const ra = a.rank ?? Number.MAX_SAFE_INTEGER;
          const rb = b.rank ?? Number.MAX_SAFE_INTEGER;
          return (ra - rb) || (a.price - b.price) || (b.count - a.count);
        }
        case 'rate-desc': {
          const da = a.rate ?? -1;
          const db = b.rate ?? -1;
          return (db - da) || ((a.rank ?? Number.MAX_SAFE_INTEGER) - (b.rank ?? Number.MAX_SAFE_INTEGER)) || (a.price - b.price);
        }
        case 'popular': {
          const pa = a.popularRank ?? Number.MAX_SAFE_INTEGER;
          const pb = b.popularRank ?? Number.MAX_SAFE_INTEGER;
          return (pa - pb) || ((a.rank ?? Number.MAX_SAFE_INTEGER) - (b.rank ?? Number.MAX_SAFE_INTEGER)) || (b.count - a.count);
        }
        case 'price-asc':
          return (a.price - b.price) || (b.count - a.count);
        case 'price-desc':
          return (b.price - a.price) || (b.count - a.count);
        case 'retail-asc': {
          const pa = a.retailPrice ?? a.price;
          const pb = b.retailPrice ?? b.price;
          return (pa - pb) || (a.price - b.price);
        }
        case 'retail-desc': {
          const pa = a.retailPrice ?? a.price;
          const pb = b.retailPrice ?? b.price;
          return (pb - pa) || (b.price - a.price);
        }
        case 'count-desc':
          return (b.count - a.count) || (a.price - b.price);
        case 'count-asc':
          return (a.count - b.count) || (a.price - b.price);
        case 'name-asc':
          return ZH_CN_COLLATOR.compare(a.countryName, b.countryName) || (a.price - b.price);
        default:
          return (a.price - b.price) || (b.count - a.count);
      }
    };

    const available = prices
      .filter(item => item.count > 0)
      .map(item => ({
        ...item,
        countryName: formatCountryName(item.countryId, item.countryName),
      }));
    const curated: HeroSmsActivationPrice[] = [];
    const others: HeroSmsActivationPrice[] = [];
    for (const item of available) {
      if (isCuratedCountry(item.countryId)) curated.push(item);
      else others.push(item);
    }

    const q = countryQuery.trim();
    if (q) {
      const matchCurated = curated
        .filter(item => matchesCountryQuery(item.countryId, item.countryName, item.countryEng, q))
        .sort(comparePrices);
      const matchOthers = others
        .filter(item => matchesCountryQuery(item.countryId, item.countryName, item.countryEng, q))
        .sort(comparePrices);
      return {
        primaryPrices: [...matchCurated, ...matchOthers],
        extraPrices: [] as HeroSmsActivationPrice[],
        hasSearchQuery: true,
      };
    }

    if (curated.length === 0) {
      return {
        primaryPrices: [...others].sort(comparePrices),
        extraPrices: [] as HeroSmsActivationPrice[],
        hasSearchQuery: false,
      };
    }

    curated.sort(comparePrices);
    others.sort(comparePrices);
    return {
      primaryPrices: curated,
      extraPrices: others,
      hasSearchQuery: false,
    };
  }, [countryQuery, countrySort, prices]);

  const purchaseDurationItems: readonly ChoiceItem[] = React.useMemo(() => {
    if (!purchaseRow) return [{ id: '20m', label: '20 分钟' }];
    const countryMeta = catalog?.countries.find(c => c.id === purchaseRow.countryId);
    const canRent = countryMeta ? countryMeta.rent : true;
    return canRent
      ? [{ id: '20m', label: '20 分钟' }, ...RENT_DURATIONS]
      : [{ id: '20m', label: '20 分钟' }];
  }, [catalog?.countries, purchaseRow]);

  const visibleHistory = React.useMemo(() => {
    const q = historyQuery.trim().toLowerCase();
    if (!q) return history;
    return history.filter(item =>
      item.phone.toLowerCase().includes(q)
      || formatPhone(item.phone, item.countryId).display.toLowerCase().includes(q)
      || formatServiceName(item.service, item.serviceName).toLowerCase().includes(q)
      || item.serviceName.toLowerCase().includes(q)
      || formatCountryName(item.countryId, item.countryName).toLowerCase().includes(q)
      || item.countryName.toLowerCase().includes(q)
      || (item.code ?? '').toLowerCase().includes(q));
  }, [history, historyQuery]);

  // ---------- 首页工具卡片 ----------
  if (!expanded) {
    return (
      <button type="button" className="tp-card" data-tool="sms" onClick={() => setExpanded(true)}>
        <span className="tp-art" aria-hidden="true">
          <i className="sms-sim" />
          <i className="sms-bubble" />
        </span>
        <span className="tp-card-name">HeroSMS</span>
      </button>
    );
  }

  const configured = Boolean(config?.configured);
  const isChoosingPlatform = tab === 'activation' && !focusedActivation && !selectedService;
  const isChoosingCountry = tab === 'activation' && !focusedActivation && Boolean(selectedService);
  const showTopBack = !standalone || (tab === 'activation' && (Boolean(focusedActivation) || Boolean(selectedService)));
  const backLabel = tab === 'activation' && focusedActivation
    ? (selectedService ? '返回选号' : '返回选择平台')
    : isChoosingCountry
      ? '返回选择平台'
      : '返回工具';
  const isSwitchingService = Boolean(selectedService) && pricesService !== selectedService;
  const isServiceBusy = catalogLoading || pricesLoading || isSwitchingService;
  const isPricesSkeleton = catalogLoading || isSwitchingService || (pricesLoading && primaryPrices.length === 0);

  return (
    <div className="tp-root sms-root" id="tool-panel-sms">
      {/* 标准标题栏 */}
      <header className="tp-head">
        {showTopBack && (
          <button
            type="button"
            className="tp-back"
            aria-label={backLabel}
            title={backLabel}
            onClick={handleTopBack}
          >
            <ChevronLeft />
          </button>
        )}
        <h1>HeroSMS</h1>
        <div className="tp-head-actions">
          {configured && (
            <>
              {balanceError ? (
                <span className="sms-balance sms-balance-error" title={balanceError}>余额异常</span>
              ) : balance !== null ? (
                <span className="sms-balance">
                  <span>余额</span>
                  <span className="mono">{formatMoney(balance)}</span>
                </span>
              ) : null}
              {!hideNotifyTrigger && (
              <Popover.Root open={notifyPrefsOpen} onOpenChange={setNotifyPrefsOpen}>
                <HoverTip content="通知与复制偏好" side="bottom" align="end" sideOffset={6} disabled={notifyPrefsOpen}>
                  <Popover.Trigger
                    type="button"
                    id="smsNotifyPrefBtn"
                    className="sms-pref-trigger"
                    aria-label="通知与复制偏好"
                  >
                    <Bell size={16} aria-hidden="true" />
                  </Popover.Trigger>
                </HoverTip>
                <Popover.Portal>
                  <Popover.Positioner className="tp-switch-positioner" side="bottom" align="end" sideOffset={6} collisionPadding={12}>
                    <Popover.Popup className="sms-pref-popover" aria-label="通知与复制偏好">
                      <div
                        className="sms-pref-row"
                        onClick={e => {
                          if ((e.target as HTMLElement).closest('[data-slot="switch"]')) return;
                          handleToggleDesktopNotify(!notifyPrefs.desktopNotify);
                        }}
                      >
                        <span className="sms-pref-row-label">收到验证码时桌面通知</span>
                        <Switch
                          aria-label="收到验证码时桌面通知"
                          checked={notifyPrefs.desktopNotify}
                          onCheckedChange={checked => handleToggleDesktopNotify(Boolean(checked))}
                        />
                      </div>
                      <div
                        className="sms-pref-row"
                        onClick={e => {
                          if ((e.target as HTMLElement).closest('[data-slot="switch"]')) return;
                          handleToggleAutoCopy(!notifyPrefs.autoCopy);
                        }}
                      >
                        <span className="sms-pref-row-label">收到后自动复制验证码</span>
                        <Switch
                          aria-label="收到后自动复制验证码"
                          checked={notifyPrefs.autoCopy}
                          onCheckedChange={checked => handleToggleAutoCopy(Boolean(checked))}
                        />
                      </div>
                    </Popover.Popup>
                  </Popover.Positioner>
                </Popover.Portal>
              </Popover.Root>
              )}
              {!standalone && (
                <button
                  className="tp-plain"
                  type="button"
                  id="smsSettingsBtn"
                  aria-expanded={settingsOpen}
                  onClick={() => setSettingsOpen(true)}
                >
                  <Settings2 /> 设置
                </button>
              )}
            </>
          )}
          {headerActions}
        </div>
      </header>

      {configError && !configured && (
        <InlineErrorNotice
          className="sms-notice"
          message={configError}
          source="hero-sms:config"
          errorCode="hero_sms_config_failed"
          actionLabel="重试"
          onAction={() => void loadConfig()}
        />
      )}

      {/* 未绑定态 */}
      {!configLoading && !configured && (
        <form className="sms-setup" onSubmit={e => void handleSaveConfig(e)}>
          <h2>绑定 HeroSMS 密钥</h2>
          <p className="sms-setup-note">
            填入个人 HeroSMS API 密钥或自定义中转口令，费用按对应账户余额结算。
          </p>
          <SecretInput
            id="smsSetupKey"
              active={active && expanded}
              value={keyDraft}
              placeholder="粘贴 API 密钥"
              autoComplete="off"
              onChange={e => setKeyDraft(e.currentTarget.value)}
            />
            {setupRelayOpen && (
              <Input
                id="smsSetupBaseUrl"
                nativeInput
                value={baseUrlDraft}
                placeholder="中转接口地址（选填，默认直连 hero-sms.com）"
                onChange={e => setBaseUrlDraft(e.currentTarget.value)}
              />
            )}
            <div className="sms-setup-actions">
              <div className="sms-setup-links">
                <button type="button" className="tp-quiet-link" onClick={openDocs}>
                  前往官网获取密钥
                </button>
                {!setupRelayOpen && (
                  <button type="button" className="tp-quiet-link" onClick={() => setSetupRelayOpen(true)}>
                    中转地址
                  </button>
                )}
              </div>
              <Button variant="default" type="submit" disabled={savingConfig}>
                {savingConfig ? '连接中…' : '保存并连接'}
              </Button>
            </div>
          </form>
      )}

      {/* 左侧当前上下文/筛选栏 + 右侧功能切换栏 */}
      {configured && (
        <div className="sms-subhead">
          <div className="sms-subhead-left">
            {tab === 'activation' && (
              focusedActivation ? (() => {
                const isBusy = busyActivationId === focusedActivation.id;
                return (
                  <div className="sms-context-bar" role="toolbar" aria-label="当前号码操作">
                    <button
                      type="button"
                      className="sms-bar-action"
                      onClick={handleTopBack}
                    >
                      <ChevronLeft size={14} aria-hidden="true" />
                      <span>{selectedService ? '选号' : '选平台'}</span>
                    </button>
                    <span className="sms-bar-meta">
                      <ServiceIcon code={focusedActivation.service} name={focusedActivation.serviceName} />
                      <span>{formatServiceName(focusedActivation.service, focusedActivation.serviceName)}</span>
                    </span>
                    {focusedActivation.countryName && (
                      <span className="sms-bar-meta">
                        <CountryFlag countryId={focusedActivation.countryId} name={focusedActivation.countryName} />
                        <span>{formatCountryName(focusedActivation.countryId, focusedActivation.countryName)}</span>
                      </span>
                    )}
                    {focusedActivation.operator && focusedActivation.operator !== 'any' && (
                      <span className="sms-bar-meta">
                        <span>{formatOperatorName(focusedActivation.operator)}</span>
                      </span>
                    )}
                    {(focusedActivation.codes.length > 0 || Boolean(focusedActivation.code)) ? (
                      <button
                        type="button"
                        className="sms-bar-action"
                        disabled={isBusy}
                        onClick={() => void handleFinishActivation(focusedActivation.id)}
                      >
                        释放号码
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="sms-bar-action sms-bar-danger"
                        disabled={isBusy}
                        onClick={() => void handleCancelActivationById(focusedActivation.id)}
                      >
                        取消并退款
                      </button>
                    )}
                  </div>
                );
              })() : isChoosingPlatform ? (
                <div className="sms-toolbar sms-platform-toolbar">
                  <SearchInput
                    label="搜索平台"
                    value={serviceQuery}
                    onChange={e => setServiceQuery(e.currentTarget.value)}
                    onKeyDown={e => {
                      if (e.key === 'Enter' && !e.nativeEvent.isComposing && filteredPlatforms.length > 0) {
                        e.preventDefault();
                        selectPlatform(filteredPlatforms[0]!.code);
                      }
                    }}
                  />
                </div>
              ) : (
                <div className="sms-toolbar">
                  <ServicePopover
                    value={selectedService}
                    label={selectedServiceName}
                    services={orderedServices}
                    loading={isServiceBusy}
                    onSelect={selectPlatform}
                  />
                  <SearchInput
                    label="搜索国家"
                    value={countryQuery}
                    onChange={e => setCountryQuery(e.currentTarget.value)}
                  />
                  <ChoiceSelect
                    label="国家排序"
                    value={countrySort}
                    items={COUNTRY_SORTS}
                    onChange={next => setCountrySort(next as CountrySort)}
                  />
                </div>
              )
            )}

            {tab === 'history' && (
              <div className="sms-toolbar">
                <SearchInput
                  label="搜索记录"
                  value={historyQuery}
                  onChange={e => setHistoryQuery(e.currentTarget.value)}
                />
              </div>
            )}
          </div>

          <Tabs
            value={tab}
            onValueChange={next => {
              const target = next as TabId;
              setTab(target);
              if (target === 'history') void loadHistory(true);
            }}
            className="sms-tabs"
          >
            <TabsList aria-label="HeroSMS 功能切换">
              <TabsTab value="activation">接码</TabsTab>
              <TabsTab value="rent">租号</TabsTab>
              <TabsTab value="history">记录</TabsTab>
            </TabsList>
          </Tabs>
        </div>
      )}

      {/* ==================== 接码 ==================== */}
      {configured && tab === 'activation' && (
        <div className="sms-workspace" id="smsPanelActivation">
          {activationsError && (
            <InlineErrorNotice
              className="sms-notice"
              message={activationsError}
              source="hero-sms:activations"
              errorCode="hero_sms_activations_failed"
              actionLabel="重试"
              onAction={() => void loadActiveActivations()}
            />
          )}

          {focusedActivation ? (() => {
            const formattedPhone = formatPhone(focusedActivation.phone, focusedActivation.countryId);
            const remaining = formatRemaining(focusedActivation.expiresAt, nowMs);
            const receivedCodes = focusedActivation.codes.length > 0
              ? focusedActivation.codes
              : (focusedActivation.code ? [focusedActivation.code] : []);
            const focusServiceName = formatServiceName(focusedActivation.service, focusedActivation.serviceName);
            const step1Title = focusServiceName ? `将下方号码填入 ${focusServiceName}` : '复制下方号码';
            const step1Done = receivedCodes.length > 0 || copiedPhoneOrderId === focusedActivation.id;
            const isBusy = busyActivationId === focusedActivation.id;
            const retryCooldownSecs = receivedCodes.length === 0 && remaining !== '已到期'
              ? getRetryCooldownRemainingSec(focusedActivation, nowMs)
              : 0;
            const showWaitRetryActions = receivedCodes.length === 0 && remaining !== '已到期';
            const rawSmsList = focusedActivation.smsTexts?.length
              ? focusedActivation.smsTexts
              : (focusedActivation.smsText ? [focusedActivation.smsText] : []);
            const retryRingCirc = 2 * Math.PI * 14;
            const handleCopyOrderPhone = (value: string, label: string) => {
              copyText(value, label);
              setCopiedPhoneOrderId(focusedActivation.id);
            };
            return (
              <section className="sms-focus" aria-label="当前接码">
                <ol className="tp-steps sms-focus-steps">
                  <li data-state={step1Done ? 'done' : 'now'}>
                    <span className="dot" aria-hidden="true">
                      {step1Done ? <Check /> : '1'}
                    </span>
                    <h2>{step1Title}</h2>
                    <div className="tp-step-body">
                      <CopyableText
                        display={formattedPhone.display}
                        copyValue={formattedPhone.copy}
                        label="手机号"
                        className="sms-focus-phone mono"
                        onCopy={handleCopyOrderPhone}
                      >
                        {formattedPhone.dial ? (
                          <span>
                            <span className="sms-phone-cc">+{formattedPhone.dial}</span>
                            {` ${formattedPhone.localDisplay}`}
                          </span>
                        ) : (
                          formattedPhone.display
                        )}
                        <Copy className="sms-copy-icon" aria-hidden="true" />
                      </CopyableText>
                    </div>
                  </li>
                  <li data-state={step1Done ? 'now' : 'todo'}>
                    <span className="dot" aria-hidden="true">2</span>
                    <h2>{receivedCodes.length > 0 ? '短信验证码' : '等待短信验证码'}</h2>
                    <div className="tp-step-body">
                      {receivedCodes.length > 0 ? (
                        <div className="sms-code-stack">
                          {receivedCodes.map(codeItem => {
                            const copyKey = `focus:${focusedActivation.id}:${codeItem}`;
                            const isCopied = copiedCodeKey === copyKey;
                            return (
                              <CopyableText
                                key={codeItem}
                                display={codeItem}
                                label="验证码"
                                className="sms-focus-code sms-code-revealed mono"
                                dataCopied={isCopied}
                                onCopy={val => copyCodeWithFeedback(val, copyKey)}
                              >
                                {isCopied ? (
                                  <span className="sms-code-copied-state">
                                    <Check className="sms-copy-icon sms-copy-check" aria-hidden="true" />
                                    <span>已复制</span>
                                  </span>
                                ) : (
                                  <>
                                    <span>{codeItem}</span>
                                    <Copy className="sms-copy-icon" aria-hidden="true" />
                                  </>
                                )}
                              </CopyableText>
                            );
                          })}
                        </div>
                      ) : (
                        <div className="sms-code-wait-row">
                          <div
                            className="sms-code-mask"
                            role="status"
                            aria-label={remaining ? `等待短信验证码 ${remaining}` : '等待短信验证码'}
                          >
                            <span className="sms-code-mask-digits mono" data-mask="849206" aria-hidden="true" />
                            <span className={`sms-code-mask-timer${remaining && /^\d/u.test(remaining) ? ' mono' : ''}`}>
                              {remaining || '等待短信'}
                            </span>
                          </div>
                          {showWaitRetryActions && (
                            <HoverTip
                              content={
                                retryCooldownSecs > 0
                                  ? `重新取号（冷却中，剩余 ${formatCooldownClock(retryCooldownSecs)}）`
                                  : '重新取号（取消旧号退款并换新号）'
                              }
                              side="right"
                              align="center"
                            >
                              <span className="sms-retry-icon-wrap">
                                <button
                                  type="button"
                                  className="sms-retry-icon-btn"
                                  aria-label={
                                    retryCooldownSecs > 0
                                      ? `重新取号，冷却剩余 ${formatCooldownClock(retryCooldownSecs)}`
                                      : '重新取号'
                                  }
                                  data-cooling={retryCooldownSecs > 0 ? 'true' : undefined}
                                  data-busy={isBusy ? 'true' : undefined}
                                  disabled={retryCooldownSecs > 0 || isBusy}
                                  onClick={() => void handleRetryActivation(focusedActivation)}
                                >
                                  {retryCooldownSecs > 0 && (
                                    <svg className="sms-retry-ring" viewBox="0 0 32 32" aria-hidden="true">
                                      <circle className="sms-retry-ring-track" cx="16" cy="16" r="14" />
                                      <circle
                                        className="sms-retry-ring-progress"
                                        cx="16"
                                        cy="16"
                                        r="14"
                                        style={{
                                          strokeDasharray: `${retryRingCirc}`,
                                          strokeDashoffset: `${retryRingCirc * (Math.min(120, retryCooldownSecs) / 120)}`,
                                        }}
                                      />
                                    </svg>
                                  )}
                                  <RotateCw
                                    size={15}
                                    className={isBusy ? 'sms-trigger-spinner' : undefined}
                                    aria-hidden="true"
                                  />
                                </button>
                              </span>
                            </HoverTip>
                          )}
                        </div>
                      )}
                    </div>
                  </li>
                </ol>

                <div className="sms-focus-disclosures">
                  {receivedCodes.length > 0 && (
                    <details className="sms-faq sms-code-details" open={codeDetailsOpen}>
                      <summary
                        onClick={event => {
                          event.preventDefault();
                          setCodeDetailsOpen(prev => !prev);
                        }}
                      >
                        <span>查看验证码信息</span>
                        <ChevronDown className="sms-faq-chev" aria-hidden="true" />
                      </summary>
                      {codeDetailsOpen && (
                        <div className="sms-faq-body">
                          <dl>
                            {rawSmsList.length > 0 && (
                              <>
                                <dt>短信原文</dt>
                                <dd className="sms-code-raw-list">
                                  {rawSmsList.map((txt, idx) => (
                                    <p key={`${idx}-${txt}`} className="sms-code-raw-text">{txt}</p>
                                  ))}
                                </dd>
                              </>
                            )}
                            <dt>运营商</dt>
                            <dd>{formatOperatorName(focusedActivation.operator)}</dd>
                            {focusedActivation.cost !== null && Number.isFinite(focusedActivation.cost) && (
                              <>
                                <dt>消费金额</dt>
                                <dd className="mono">{formatTierPrice(focusedActivation.cost)}</dd>
                              </>
                            )}
                            {focusedActivation.createdAt && (
                              <>
                                <dt>取号时间</dt>
                                <dd className="mono">{formatDetailTime(focusedActivation.createdAt) || focusedActivation.createdAt}</dd>
                              </>
                            )}
                            {focusedActivation.receivedAt && (
                              <>
                                <dt>收码时间</dt>
                                <dd className="mono">{formatDetailTime(focusedActivation.receivedAt) || focusedActivation.receivedAt}</dd>
                              </>
                            )}
                            <dt>订单编号</dt>
                            <dd className="mono">{focusedActivation.id}</dd>
                          </dl>
                        </div>
                      )}
                    </details>
                  )}

                  <details className="sms-faq sms-help-faq">
                    <summary>
                      <span>收不到码或填号说明</span>
                      <ChevronDown className="sms-faq-chev" aria-hidden="true" />
                    </summary>
                    <div className="sms-faq-body">
                      <dl>
                        <dt>怎么填号码</dt>
                        <dd>
                          {formattedPhone.dial && formattedPhone.local ? (
                            <>
                              点击上方号码复制含 +{formattedPhone.dial} 区号的完整格式；若
                              {focusServiceName ? ` ${focusServiceName} ` : '目标网站'}
                              已选好国家区号，可点{' '}
                              <button
                                type="button"
                                className="sms-inline-action"
                                onClick={() => handleCopyOrderPhone(formattedPhone.local, '不含区号手机号')}
                              >
                                复制不含区号
                              </button>
                              {' '}仅粘贴本地号码。
                            </>
                          ) : (
                            <>
                              点击上方号码即可一键复制，粘贴到
                              {focusServiceName ? ` ${focusServiceName} ` : '目标网站'}
                              发送验证短信。
                            </>
                          )}
                        </dd>
                        <dt>等待与退款</dt>
                        <dd>
                          {receivedCodes.length === 0 ? (
                            <>
                              短信通常 1–2 分钟内自动显示，无需手动刷新；满 2 分钟未收到可直接{' '}
                              <button
                                type="button"
                                className="sms-inline-action sms-inline-danger"
                                disabled={isBusy}
                                onClick={() => void handleCancelActivationById(focusedActivation.id)}
                              >
                                取消并退款
                              </button>
                              {' '}或点击右侧重取图标换号，倒计时结束未收到也会自动退回。
                            </>
                          ) : (
                            '短信通常 1–2 分钟内自动显示；未收到短信时，满 2 分钟可取消并退款，倒计时结束未收到也会自动退回。'
                          )}
                        </dd>
                        <dt>多条短信</dt>
                        <dd>收到首条验证码后会自动继续接收后续短信，无需重新取号；验证完成后直接返回选号或关闭页面即可。</dd>
                        <dt>排查建议</dt>
                        <dd>优先选用到达率较高的国家与运营商，必要时切换更高价位号池，并让代理 IP 尽量与号码国家一致。</dd>
                      </dl>
                    </div>
                  </details>
                </div>
              </section>
            );
          })() : isChoosingPlatform ? (
            <section className="sms-section sms-platform-section" aria-label="选择平台">
              {catalogError ? (
                <InlineErrorNotice
                  className="sms-notice"
                  message={catalogError}
                  source="hero-sms:catalog"
                  errorCode="hero_sms_catalog_failed"
                  actionLabel="重试"
                  onAction={() => void loadCatalog(true)}
                />
              ) : catalogLoading && orderedServices.length === 0 ? (
                <div
                  className="sms-platform-scroll sms-platform-grid sms-skeleton-list"
                  role="status"
                  aria-live="polite"
                  aria-busy="true"
                  aria-label="正在加载平台列表"
                >
                  {PLATFORM_SKELETON_WIDTHS.map((width, idx) => (
                    <div key={idx} className="sms-platform-card sms-skeleton-row" aria-hidden="true">
                      <span
                        className="sms-skeleton-bar sms-skeleton-app"
                        style={{ animationDelay: `${idx * 35}ms` }}
                      />
                      <span
                        className="sms-skeleton-bar sms-skeleton-name"
                        style={{ width, animationDelay: `${idx * 35}ms` }}
                      />
                    </div>
                  ))}
                </div>
              ) : filteredPlatforms.length === 0 ? (
                <p className="sms-empty">无匹配平台</p>
              ) : (
                <>
                  <p className="sms-step-prompt">选择需要接收验证码的平台</p>
                  <div
                    ref={platformsScrollFadeRef}
                    className="sms-platform-scroll sms-platform-grid"
                    role="list"
                    aria-label="可选平台"
                  >
                    {filteredPlatforms.map(svc => (
                      <button
                        key={svc.code}
                        type="button"
                        className="sms-platform-card"
                        data-service={svc.code}
                        onClick={() => selectPlatform(svc.code)}
                      >
                        <ServiceIcon code={svc.code} name={svc.name} />
                        <span className="sms-platform-name">{svc.name}</span>
                      </button>
                    ))}
                  </div>
                </>
              )}
            </section>
          ) : (
            <section className="sms-section" aria-label="选择国家">
              {catalogError ? (
                <InlineErrorNotice
                  className="sms-notice"
                  message={catalogError}
                  source="hero-sms:catalog"
                  errorCode="hero_sms_catalog_failed"
                  actionLabel="重试"
                  onAction={() => void loadCatalog(true)}
                />
              ) : pricesError ? (
                <InlineErrorNotice
                  className="sms-notice"
                  message={pricesError}
                  source="hero-sms:prices"
                  errorCode="hero_sms_prices_failed"
                  actionLabel="重试"
                  onAction={() => void loadPricesForService(selectedService)}
                />
              ) : isPricesSkeleton ? (
                <div
                  className="sms-scroll sms-skeleton-list"
                  role="status"
                  aria-live="polite"
                  aria-busy="true"
                  aria-label="正在加载国家报价"
                >
                  {COUNTRY_SKELETON_WIDTHS.map((width, idx) => (
                    <div key={idx} className="sms-row sms-skeleton-row" aria-hidden="true">
                      <span className="sms-row-lead">
                        <span
                          className="sms-skeleton-bar sms-skeleton-flag"
                          style={{ animationDelay: `${idx * 45}ms` }}
                        />
                        <span
                          className="sms-skeleton-bar sms-skeleton-name"
                          style={{ width, animationDelay: `${idx * 45}ms` }}
                        />
                      </span>
                      <span className="sms-row-right">
                        <span
                          className="sms-skeleton-bar sms-skeleton-price"
                          style={{ animationDelay: `${idx * 45}ms` }}
                        />
                      </span>
                    </div>
                  ))}
                </div>
              ) : primaryPrices.length === 0 ? (
                <p className="sms-empty">暂无可用号码</p>
              ) : (() => {
                const renderCountryRow = (row: HeroSmsActivationPrice) => {
                  const ordering = orderingCountry === row.countryId;
                  const ratePct = row.rate !== null && row.rate !== undefined && Number.isFinite(row.rate)
                    ? Math.round(row.rate)
                    : null;
                  const isLowRate = ratePct !== null && ratePct < 15;
                  return (
                    <button
                      key={row.countryId}
                      type="button"
                      className="sms-row sms-action-row"
                      data-low-rate={isLowRate ? 'true' : undefined}
                      disabled={orderingCountry !== null}
                      onPointerEnter={event => {
                        hoveredCountryElRef.current = event.currentTarget;
                        setHoveredCountryRow(row);
                      }}
                      onPointerMove={event => {
                        if (hoveredCountryRow?.countryId !== row.countryId) {
                          hoveredCountryElRef.current = event.currentTarget;
                          setHoveredCountryRow(row);
                        }
                      }}
                      onFocus={event => {
                        hoveredCountryElRef.current = event.currentTarget;
                        setHoveredCountryRow(row);
                      }}
                      onBlur={() => {
                        hoveredCountryElRef.current = null;
                        setHoveredCountryRow(null);
                      }}
                      onClick={() => openPurchaseDialog(row)}
                    >
                      <span className="sms-row-lead">
                        <CountryFlag countryId={row.countryId} name={row.countryName} eng={row.countryEng} />
                        <span className="sms-row-title">{row.countryName}</span>
                      </span>
                      <span className="sms-row-right">
                        {ordering ? (
                          <span className="sms-row-busy">取号中…</span>
                        ) : (
                          <span className="sms-offer-price mono">{formatMoney(row.price)}</span>
                        )}
                      </span>
                    </button>
                  );
                };
                const hoveredRatePct = hoveredCountryRow?.rate !== null
                  && hoveredCountryRow?.rate !== undefined
                  && Number.isFinite(hoveredCountryRow.rate)
                  ? Math.round(hoveredCountryRow.rate)
                  : null;
                const countryCompanionCard = hoveredCountryRow && !purchaseRow && typeof document !== 'undefined' && document.body
                  ? createPortal(
                    <aside
                      ref={countryCardRef}
                      className="model-spec-card sms-spec-card sms-country-spec-card"
                      data-side={countryCardPos.side}
                      data-visible={countryCardPos.positioned ? 'true' : 'false'}
                      style={{ left: `${countryCardPos.left}px`, top: `${countryCardPos.top}px` }}
                      aria-live="polite"
                    >
                      <div className="model-spec-grid">
                        {hoveredRatePct !== null && (
                          <>
                            <span className="model-spec-key">近 24 小时到达率</span>
                            <span
                              className={`model-spec-val mono${hoveredRatePct >= 40 ? ' is-good' : hoveredRatePct < 15 ? ' is-low' : ''}`}
                            >
                              {hoveredRatePct}%
                            </span>
                          </>
                        )}
                        <span className="model-spec-key">当前余量</span>
                        <span className={`model-spec-val mono${hoveredCountryRow.count <= 20 ? ' is-low' : ''}`}>
                          {hoveredCountryRow.count.toLocaleString('zh-CN')}
                        </span>
                        {hoveredCountryRow.retailPrice !== null && Number.isFinite(hoveredCountryRow.retailPrice) && (
                          <>
                            <span className="model-spec-key">参考零售价</span>
                            <span className="model-spec-val mono">{formatTierPrice(hoveredCountryRow.retailPrice)}</span>
                          </>
                        )}
                      </div>
                    </aside>,
                    document.body,
                  )
                  : null;
                return (
                  <>
                    <div
                      key={pricesService || 'prices'}
                      ref={node => {
                        pricesScrollElRef.current = node;
                        pricesScrollFadeRef(node);
                      }}
                      className="sms-scroll"
                      data-refreshing={pricesLoading ? 'true' : undefined}
                      aria-busy={pricesLoading || undefined}
                      role="list"
                      aria-label="国家报价列表"
                      onPointerLeave={() => {
                        hoveredCountryElRef.current = null;
                        setHoveredCountryRow(null);
                      }}
                      onScroll={() => {
                        if (hoveredCountryElRef.current) {
                          hoveredCountryElRef.current = null;
                          setHoveredCountryRow(null);
                        }
                      }}
                    >
                      {primaryPrices.map(renderCountryRow)}
                      {!hasSearchQuery && extraPrices.length > 0 && (
                        showAllCountries ? (
                          <>
                            <div className="sms-extra-head" role="separator" aria-label={`其余国家，共 ${extraPrices.length} 个`}>
                              <span>其余国家（{extraPrices.length}）</span>
                              <button
                                type="button"
                                className="sms-extra-toggle"
                                onClick={() => setShowAllCountries(false)}
                              >
                                <span>收起</span>
                                <ChevronUp aria-hidden="true" />
                              </button>
                            </div>
                            {extraPrices.map(renderCountryRow)}
                            <button
                              type="button"
                              className="sms-more-btn"
                              onClick={() => setShowAllCountries(false)}
                            >
                              <span>收起其余国家</span>
                              <ChevronUp aria-hidden="true" />
                            </button>
                          </>
                        ) : (
                          <button
                            type="button"
                            className="sms-more-btn"
                            onClick={() => setShowAllCountries(true)}
                          >
                            <span>查看其余 {extraPrices.length} 个国家</span>
                            <ChevronDown aria-hidden="true" />
                          </button>
                        )
                      )}
                    </div>
                    {countryCompanionCard}
                  </>
                );
              })()}
            </section>
          )}
        </div>
      )}

      {/* ==================== 租号 ==================== */}
      {configured && tab === 'rent' && (
        <div className="sms-workspace" id="smsPanelRent">
          {rents.length > 0 ? (
            <section className="sms-section" aria-label="当前已租号码">
              {rentsError && (
                <InlineErrorNotice
                  className="sms-notice"
                  message={rentsError}
                  source="hero-sms:rents"
                  errorCode="hero_sms_rents_failed"
                  actionLabel="重试"
                  onAction={() => void loadRents()}
                />
              )}
              <div className="sms-list">
                {rents.map(rent => {
                  const formattedPhone = formatPhone(rent.phone, rent.countryId);
                  const remaining = formatRemaining(rent.endDate, nowMs);
                  const inboxOpen = openInboxId === rent.id;
                  const inbox = rentInboxes[rent.id];
                  const inboxLoading = loadingInboxId === rent.id;
                  const inboxErr = inboxErrors[rent.id] || '';
                  const extendingThis = extendRentId === rent.id;
                  const busy = busyRentId === rent.id;
                  return (
                    <div key={rent.id} className="sms-active-item">
                      <div className="sms-active-row">
                        <div className="sms-active-id">
                          <CopyableText
                            display={formattedPhone.display}
                            copyValue={formattedPhone.copy}
                            label="手机号"
                            className="sms-phone-btn mono"
                            onCopy={copyText}
                          />
                          <span className="sms-meta">
                            <span className="sms-meta-pair">
                              <ServiceIcon code={rent.service} name={rent.serviceName} />
                              <span>{formatServiceName(rent.service, rent.serviceName)}</span>
                            </span>
                            {rent.countryName && (
                              <span className="sms-meta-pair">
                                <CountryFlag countryId={rent.countryId} name={rent.countryName} />
                                <span>{formatCountryName(rent.countryId, rent.countryName)}</span>
                              </span>
                            )}
                            {remaining && <span className="sms-meta-time">{remaining}</span>}
                          </span>
                        </div>

                        <div className="sms-row-actions">
                          <Button
                            variant="ghost"
                            size="sm"
                            type="button"
                            aria-expanded={inboxOpen}
                            onClick={() => toggleInbox(rent.id)}
                          >
                            短信
                            {inboxOpen ? <ChevronUp size={14} aria-hidden="true" /> : <ChevronDown size={14} aria-hidden="true" />}
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            type="button"
                            aria-expanded={extendingThis}
                            onClick={() => setExtendRentId(cur => (cur === rent.id ? '' : rent.id))}
                          >
                            续租
                          </Button>
                          <Menu.Root>
                            <Menu.Trigger
                              type="button"
                              className="btn control-ghost control-icon sms-more-trigger"
                              aria-label={`${rent.phone} 的更多操作`}
                              disabled={busy}
                            >
                              <Ellipsis size={15} aria-hidden="true" />
                            </Menu.Trigger>
                            <Menu.Portal>
                              <Menu.Positioner className="conversation-header-menu-positioner" align="end" sideOffset={4}>
                                <Menu.Popup className="conversation-header-menu provider-menu">
                                  <Menu.Item
                                    className="conversation-header-menu-item"
                                    data-danger="true"
                                    onClick={() => void handleRentStatusAction(rent, 1)}
                                  >
                                    结束租号
                                  </Menu.Item>
                                  <Menu.Item
                                    className="conversation-header-menu-item tp-remove-item"
                                    data-danger="true"
                                    onClick={() => void handleRentStatusAction(rent, 2)}
                                  >
                                    取消退款
                                  </Menu.Item>
                                </Menu.Popup>
                              </Menu.Positioner>
                            </Menu.Portal>
                          </Menu.Root>
                        </div>
                      </div>

                      {extendingThis && (
                        <div className="sms-disclosure sms-extend-row">
                          <ChoiceSelect
                            label="续租时长"
                            value={extendHours}
                            items={EXTEND_DURATIONS}
                            onChange={setExtendHours}
                          />
                          <span className="sms-extend-quote mono">
                            {extendQuoteLoading
                              ? '查询中…'
                              : extendQuoteError
                                ? extendQuoteError
                                : extendQuote?.price !== null && extendQuote?.price !== undefined
                                  ? formatMoney(extendQuote.price)
                                  : '—'}
                          </span>
                          <div className="sms-row-actions">
                            <Button variant="ghost" size="sm" type="button" onClick={() => setExtendRentId('')}>
                              取消
                            </Button>
                            <Button
                              variant="default"
                              size="sm"
                              type="button"
                              disabled={extendingRent}
                              onClick={() => void handleContinueRent(rent)}
                            >
                              {extendingRent ? '续租中…' : '确认续租'}
                            </Button>
                          </div>
                        </div>
                      )}

                      {inboxOpen && (
                        <div className="sms-disclosure sms-inbox">
                          {inboxErr ? (
                            <p className="sms-inline-error" role="alert">{inboxErr}</p>
                          ) : inboxLoading && !inbox ? (
                            <p className="sms-empty">读取中…</p>
                          ) : !inbox || inbox.messages.length === 0 ? (
                            <p className="sms-empty">暂无短信</p>
                          ) : (
                            <ul className="sms-inbox-list">
                              {inbox.messages.map(msg => (
                                <li key={msg.id} className="sms-inbox-item">
                                  <div className="sms-inbox-row">
                                    <strong>{msg.phoneFrom || msg.service || '短信'}</strong>
                                    <span className="sms-row-sub">{formatShortTime(msg.date)}</span>
                                    {msg.extractedCode ? (() => {
                                      const copyKey = `inbox:${rent.id}:${msg.id}`;
                                      const isCopied = copiedCodeKey === copyKey;
                                      return (
                                        <CopyableText
                                          display={msg.extractedCode}
                                          label="验证码"
                                          className="sms-code-link sms-inbox-code mono"
                                          dataCopied={isCopied}
                                          reserveLabel={msg.extractedCode}
                                          onCopy={val => copyCodeWithFeedback(val, copyKey)}
                                        >
                                          {isCopied ? (
                                            <span className="sms-code-copied-inline">
                                              <Check size={12} aria-hidden="true" />
                                              <span>已复制</span>
                                            </span>
                                          ) : (
                                            <span>{msg.extractedCode}</span>
                                          )}
                                        </CopyableText>
                                      );
                                    })() : (
                                      <span className="sms-disclosure-text">{msg.text}</span>
                                    )}
                                  </div>
                                </li>
                              ))}
                            </ul>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </section>
          ) : (
            <p className="sms-empty">暂无租用中的号码</p>
          )}
        </div>
      )}

      {/* ==================== 记录 ==================== */}
      {configured && tab === 'history' && (
        <div className="sms-workspace" id="smsPanelHistory">
          {historyError && (
            <InlineErrorNotice
              className="sms-notice"
              message={historyError}
              source="hero-sms:history"
              errorCode="hero_sms_history_failed"
              actionLabel="重试"
              onAction={() => void loadHistory(false)}
            />
          )}

          {visibleHistory.length === 0 ? (
            <p className="sms-empty">暂无记录</p>
          ) : (
            <div className="sms-list">
              {visibleHistory.map(item => {
                const formattedPhone = formatPhone(item.phone, item.countryId);
                const liveWaiting = item.kind === 'activation'
                  && !item.code
                  && activations.some(act => act.id === item.id && !act.code);
                return (
                  <div key={`${item.kind}-${item.id}`} className="sms-history-row">
                    <div className="sms-history-line">
                      <CopyableText
                        display={formattedPhone.display}
                        copyValue={formattedPhone.copy}
                        label="手机号"
                        className="sms-phone-btn mono"
                        onCopy={copyText}
                      />
                      <span className="sms-meta-pair sms-history-svc">
                        <ServiceIcon code={item.service} name={item.serviceName} />
                        <span>{formatServiceName(item.service, item.serviceName)}</span>
                      </span>
                      {item.countryName && (
                        <span className="sms-meta-pair sms-history-country">
                          <CountryFlag countryId={item.countryId} name={item.countryName} />
                          <span>{formatCountryName(item.countryId, item.countryName)}</span>
                        </span>
                      )}
                    </div>
                    <div className="sms-history-right">
                      {(item.codes.length > 0 || Boolean(item.code)) ? (
                        (item.codes.length > 0 ? item.codes : [item.code!]).map(codeVal => {
                          const copyKey = `history:${item.kind}:${item.id}:${codeVal}`;
                          const isCopied = copiedCodeKey === copyKey;
                          return (
                            <CopyableText
                              key={codeVal}
                              display={codeVal}
                              label="验证码"
                              className="sms-code-link mono"
                              dataCopied={isCopied}
                              reserveLabel={codeVal}
                              onCopy={val => copyCodeWithFeedback(val, copyKey)}
                            >
                              {isCopied ? (
                                <span className="sms-code-copied-inline">
                                  <Check size={12} aria-hidden="true" />
                                  <span>已复制</span>
                                </span>
                              ) : (
                                <span>{codeVal}</span>
                              )}
                            </CopyableText>
                          );
                        })
                      ) : liveWaiting ? (
                        <>
                          <button
                            type="button"
                            className="tp-quiet-link"
                            onClick={() => {
                              setFocusedActivationId(item.id);
                              setTab('activation');
                            }}
                          >
                            等待验证码
                          </button>
                          <Button
                            variant="danger-ghost"
                            size="sm"
                            type="button"
                            disabled={busyActivationId === item.id}
                            onClick={() => void handleCancelActivationById(item.id)}
                          >
                            取消并退款
                          </Button>
                        </>
                      ) : item.status === 'canceled' ? (
                        <span className="sms-row-sub">已取消</span>
                      ) : null}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}

      {/* 右侧设置抽屉 */}
      {!standalone && (
      <SidePanel
        open={configured && settingsOpen}
        onOpenChange={setSettingsOpen}
        title="HeroSMS 设置"
        closeLabel="关闭设置"
        id="smsSettings"
      >
        <form className="sms-sheet-form" onSubmit={e => void handleSaveConfig(e)}>
          <div className="field-row">
            <label className="fr-label" htmlFor="smsApiKeyInput">API 密钥</label>
            <div className="fr-value">
              <SecretInput
                id="smsApiKeyInput"
                active={active && expanded && settingsOpen}
                value={keyDraft}
                placeholder="个人 API 密钥"
                autoComplete="off"
                onChange={e => setKeyDraft(e.currentTarget.value)}
              />
            </div>
          </div>
          <div className="field-row">
            <label className="fr-label" htmlFor="smsBaseUrlInput">中转地址</label>
            <div className="fr-value">
              <Input
                id="smsBaseUrlInput"
                nativeInput
                value={baseUrlDraft}
                placeholder="选填，默认直连 hero-sms.com"
                onChange={e => setBaseUrlDraft(e.currentTarget.value)}
              />
            </div>
          </div>
          {configError && <p className="sms-inline-error" role="alert">{configError}</p>}
          <div className="sms-sheet-foot">
            <div className="sms-row-actions">
              <Button
                variant="danger-ghost"
                size="sm"
                type="button"
                className="provider-text-action configuration-destructive"
                reserveLabel="处理中…"
                disabled={clearingKey || savingConfig}
                onClick={() => void handleClearKey()}
              >
                {clearingKey ? '处理中…' : '退出账号'}
              </Button>
              <Button variant="outline" size="sm" type="button" onClick={openDocs}>
                官网充值 <ExternalLink size={14} aria-hidden="true" />
              </Button>
              <Button variant="default" size="sm" type="submit" reserveLabel="保存中…" disabled={savingConfig}>
                {savingConfig ? '保存中…' : '保存'}
              </Button>
            </div>
          </div>
        </form>
      </SidePanel>
      )}

      {/* 号码购买弹窗 */}
      <Dialog.Root
        open={purchaseRow !== null}
        onOpenChange={open => {
          if (!open && !submittingPurchase) setPurchaseRow(null);
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className="fixed inset-0 z-(--z-dialog) bg-black/32 backdrop-blur-[2px] transition-opacity duration-180 motion-reduce:duration-150 data-starting-style:opacity-0 data-ending-style:opacity-0 dark:bg-black/55" />
          <Dialog.Popup
            className="sms-purchase-dialog fixed top-1/2 left-1/2 z-(--z-dialog) w-[calc(100%-2rem)] max-w-[432px] -translate-x-1/2 -translate-y-1/2 rounded-2xl border border-border bg-popover px-[26px] py-6 text-popover-foreground shadow-[var(--shadow-key)] transition-[opacity,transform] duration-180 [transition-timing-function:cubic-bezier(.32,.72,0,1)] motion-reduce:transition-opacity motion-reduce:duration-150 data-starting-style:scale-[.97] data-starting-style:opacity-0 motion-reduce:data-starting-style:scale-100 data-ending-style:scale-[.97] data-ending-style:opacity-0 motion-reduce:data-ending-style:scale-100"
          >
            {purchaseRow && (
              <>
                <div className="sms-purchase-head">
                  <Dialog.Title className="sms-purchase-title">
                    <span className="sms-meta-pair">
                      <ServiceIcon code={selectedService} name={selectedServiceName} />
                      <span>{selectedServiceName}</span>
                    </span>
                    <span className="sms-meta-pair">
                      <CountryFlag
                        countryId={purchaseRow.countryId}
                        name={purchaseRow.countryName}
                        eng={purchaseRow.countryEng}
                      />
                      <span>{purchaseRow.countryName}</span>
                    </span>
                  </Dialog.Title>
                  <div className="sms-purchase-price">
                    {purchaseDuration === '20m' ? (
                      selectedPurchaseTier ? (
                        <strong className="mono">{formatTierPrice(selectedPurchaseTier.price)}</strong>
                      ) : selectedOperatorOffer?.price !== null && selectedOperatorOffer?.price !== undefined && Number.isFinite(selectedOperatorOffer.price) ? (
                        <strong className="mono">{formatMoney(selectedOperatorOffer.price)}</strong>
                      ) : (
                        <strong className="mono">{formatMoney(purchaseRow.price)}</strong>
                      )
                    ) : purchaseRentLoading ? (
                      <span className="sms-purchase-status">查询中…</span>
                    ) : purchaseRentOffer ? (
                      <strong className="mono">{formatMoney(purchaseRentOffer.cost)}</strong>
                    ) : (
                      <span className="sms-purchase-status">—</span>
                    )}
                  </div>
                </div>

                <div className="sms-purchase-rows">
                  <div className="sms-purchase-row">
                    <span className="sms-purchase-label">验证类型</span>
                    <div ref={verifySegRef} className="sms-verify-seg" role="radiogroup" aria-label="验证类型">
                      <span ref={verifyPillRef} className="sliding-pill" aria-hidden="true" />
                      {VERIFICATION_MODES.map(mode => {
                        const isRentMode = purchaseDuration !== '20m';
                        const disabled = isRentMode && mode.id !== '0';
                        const selected = isRentMode ? mode.id === '0' : purchaseVerification === mode.id;
                        return (
                          <button
                            key={mode.id}
                            type="button"
                            role="radio"
                            aria-checked={selected}
                            disabled={disabled}
                            className="sms-verify-btn"
                            data-active={selected ? 'true' : undefined}
                            onClick={() => setPurchaseVerification(mode.id)}
                          >
                            {mode.label}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="sms-purchase-row">
                    <span className="sms-purchase-label">时长</span>
                    <div className="sms-duration-select">
                      <ChoiceSelect
                        label="时长"
                        menuClassName="sms-duration-menu"
                        value={purchaseDuration}
                        items={purchaseDurationItems}
                        onChange={next => {
                          setPurchaseDuration(next);
                          if (next !== '20m') setPurchaseVerification('0');
                        }}
                      />
                    </div>
                  </div>

                  {purchaseDuration === '20m' && purchaseOperatorsState !== 'legacy' && (
                    <div className="sms-purchase-row">
                      <span className="sms-purchase-label">运营商</span>
                      {purchaseOperatorsState === 'loading' ? (
                        <span className="sms-purchase-static sms-purchase-loading">
                          <Loader2 size={13} className="sms-trigger-spinner" aria-hidden="true" />
                          <span>加载中…</span>
                        </span>
                      ) : showOperatorPicker ? (
                        <OperatorPicker
                          value={purchaseOperator}
                          offers={purchaseOperatorOffers}
                          loading={purchaseOperatorsLoading}
                          onChange={nextCode => {
                            userPickedOperatorRef.current = true;
                            setPurchaseOperator(nextCode);
                          }}
                        />
                      ) : (
                        <span className="sms-purchase-static">任意运营商</span>
                      )}
                    </div>
                  )}

                  {purchaseDuration === '20m' && purchaseTiers.length > 1 ? (
                    <div className="sms-purchase-row">
                      <span className="sms-purchase-label">价格档位</span>
                      <PriceTierPicker
                        value={purchaseTierKey}
                        row={purchaseRow}
                        tiers={purchaseTiers}
                        defaultPrice={selectedOperatorOffer?.price ?? purchaseRow.price}
                        defaultCount={selectedOperatorOffer?.count}
                        defaultRetailPrice={selectedOperatorOffer?.retailPrice}
                        onChange={setPurchaseTierKey}
                      />
                    </div>
                  ) : purchaseDuration === '20m' && purchaseTiers.length === 1 && ((purchaseRow.priceTiers?.length ?? 0) > 1 || purchaseOperatorsState === 'loading') ? (
                    <div className="sms-purchase-row">
                      <span className="sms-purchase-label">价格档位</span>
                      <span className="sms-purchase-static">默认分配</span>
                    </div>
                  ) : purchaseDuration === '20m' && purchaseTiers.length === 0 && pricesTiersDegraded ? (
                    <div className="sms-purchase-row">
                      <span className="sms-purchase-label">价格档位</span>
                      <div className="sms-tier-degraded">
                        <span className="sms-tier-degraded-text">
                          {pricesLoading ? '正在重新获取档位…' : '平台限流，暂仅支持默认分配'}
                        </span>
                        <button
                          type="button"
                          className="tp-quiet-link"
                          disabled={pricesLoading}
                          onClick={() => void loadPricesForService(selectedService, true)}
                        >
                          刷新档位
                        </button>
                      </div>
                    </div>
                  ) : null}
                </div>

                {purchaseDuration !== '20m' && purchaseRentError ? (
                  <p className="sms-inline-error" role="alert">{purchaseRentError}</p>
                ) : null}

                <div className="sms-purchase-foot">
                  <div className="sms-purchase-actions">
                    <Button
                      variant="ghost"
                      type="button"
                      disabled={submittingPurchase}
                      onClick={() => setPurchaseRow(null)}
                    >
                      取消
                    </Button>
                    <Button
                      variant="default"
                      type="button"
                      className="sms-purchase-submit"
                      reserveLabel="处理中…"
                      disabled={submittingPurchase || (purchaseDuration !== '20m' && (!purchaseRentOffer || purchaseRentLoading))}
                      onClick={() => void handleSubmitPurchase()}
                    >
                      {submittingPurchase ? '处理中…' : '购买'}
                    </Button>
                  </div>
                </div>
              </>
            )}
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
    </div>
  );
}
