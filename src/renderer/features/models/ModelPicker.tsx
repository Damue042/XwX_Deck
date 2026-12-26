import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import { createPortal } from 'react-dom';
import { Popover } from '@base-ui/react/popover';
import { Check, ChevronDown, Eye, Lightbulb, Pin, RefreshCw, Wrench, X } from 'lucide-react';
import type { ModelCatalogEntry } from '@/bridge/types';
import type { ChoiceFooterAction } from '@/components/ui/choice-select';
import { useScrollFadeRef } from '@/lib/usePageScroll';
import { isUnavailableModel, isNonConversationalModel } from '../../../shared/modelAvailability';
import { isKnownNonConversationalModel } from '../../../shared/codex-protocol-policy';
import { formatContextWindow } from '../../../shared/codexContextVariants';
import { findModelPrice } from '../../../shared/trace-pricing';

const VENDOR_ORDER = [
  'Anthropic',
  'DeepSeek',
  'Google',
  'Kimi',
  'MiniMax',
  'OpenAI',
  'xAI',
  '千问',
  '阿里百炼',
  '豆包',
  '火山方舟',
  '智谱',
  '小米',
  'Amazon',
  'Microsoft',
  'IBM',
  'Baidu',
  '01.AI',
  'Mistral',
  'Cohere',
  'Meta',
  'StepFun',
  'Tencent',
  'NVIDIA',
  'Perplexity',
  'LongCat',
  'AI21',
  'Inception',
  'Bailing',
  'NousResearch',
  'Upstage',
  'Reka',
  'Liquid',
  'Writer',
  'AllenAI',
  'AionLabs',
  'Arcee',
  'Sakana',
  'Poolside',
  'ThinkingMachines',
  'Morph',
  'Relace',
  'Perceptron',
  'Baichuan',
  'InternLM',
  '已配置',
  '其他',
];

const TRANSLATABLE_VENDORS = new Set([
  '千问',
  '阿里百炼',
  '豆包',
  '火山方舟',
  '智谱',
  '小米',
  '已配置',
  '其他',
  'ChatGPT 官方登录',
  'ChatGPT API 授权',
  'ChatGPT 订阅',
  'Claude 订阅',
  'GitHub Copilot 订阅',
  'Cursor 订阅',
  'Kiro 订阅',
  'Grok 订阅',
]);

function displayVendor(vendor: string | undefined): string | undefined {
  const trimmed = vendor?.trim();
  if (!trimmed) return undefined;
  return TRANSLATABLE_VENDORS.has(trimmed) ? t(trimmed) : trimmed;
}

function vendorRank(vendor: string): number {
  const i = VENDOR_ORDER.indexOf(vendor);
  return i === -1 ? VENDOR_ORDER.length : i;
}

export function selectableModelIds(catalog: readonly ModelCatalogEntry[]): string[] {
  return catalog.filter(model => !isUnavailableModel(model) && !isNonConversationalModel(model))
    .sort((a, b) => {
      const vendorDiff = vendorRank(a.vendor) - vendorRank(b.vendor);
      if (vendorDiff !== 0) return vendorDiff;
      const baseDiff = stripContextSuffix(a.id).localeCompare(stripContextSuffix(b.id));
      if (baseDiff !== 0) return baseDiff;
      const aTokens = parseBracketContextTokens(a.id) ?? 0;
      const bTokens = parseBracketContextTokens(b.id) ?? 0;
      return aTokens - bTokens || a.id.localeCompare(b.id);
    })
    .map(model => model.id);
}

export function codexModelCatalog(catalog: readonly ModelCatalogEntry[], configuredId?: string): ModelCatalogEntry[] {
  const models = new Map(catalog.map(model => [model.id, model]));
  if (configuredId && !models.has(configuredId)) {
    models.set(configuredId, { id: configuredId, vendor: t('已配置'), configuredFallback: true, protocols: [], clients: ['codex'] });
  }
  return [...models.values()].filter(model => !isKnownNonConversationalModel(model.id)
    && (!Array.isArray(model.clients) || model.clients.includes('codex') || model.configuredFallback === true || model.vendor === '已配置'))
    .sort((a, b) => a.id.localeCompare(b.id));
}

// ---- Pinned models persistence (localStorage, cross-instance synchronized) ----

const PINNED_MODELS_STORAGE_KEY = 'xwxdeck.pinnedModels';
const EMPTY_PINS: readonly string[] = [];
const pinListeners = new Set<() => void>();
let cachedPinRaw: string | null | undefined = undefined;
let cachedPins: readonly string[] = EMPTY_PINS;
let storageEventWired = false;

function parsePinnedIds(raw: string | null): readonly string[] {
  if (!raw) return EMPTY_PINS;
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return EMPTY_PINS;
    const unique = [...new Set(parsed.filter((item): item is string => typeof item === 'string' && item.trim().length > 0))];
    return unique.length ? unique : EMPTY_PINS;
  } catch {
    return EMPTY_PINS;
  }
}

function readPinnedSnapshot(): readonly string[] {
  try {
    if (typeof localStorage === 'undefined') return cachedPins;
    const raw = localStorage.getItem(PINNED_MODELS_STORAGE_KEY);
    if (raw !== cachedPinRaw) {
      cachedPinRaw = raw;
      cachedPins = parsePinnedIds(raw);
    }
    return cachedPins;
  } catch {
    return cachedPins;
  }
}

function writePinnedIds(next: readonly string[]): void {
  const serialized = JSON.stringify(next);
  cachedPins = next.length ? next : EMPTY_PINS;
  cachedPinRaw = serialized;
  try {
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(PINNED_MODELS_STORAGE_KEY, serialized);
    }
  } catch {
    // Keep in-memory state if storage is unavailable or full.
  }
  for (const listener of pinListeners) listener();
}

function togglePinnedModel(modelId: string): boolean {
  const current = readPinnedSnapshot();
  const exists = current.includes(modelId);
  const next = exists ? current.filter(id => id !== modelId) : [...current, modelId];
  writePinnedIds(next);
  return !exists;
}

function subscribePinnedModels(listener: () => void): () => void {
  pinListeners.add(listener);
  if (!storageEventWired && typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
    storageEventWired = true;
    window.addEventListener('storage', event => {
      if (event.key === null || event.key === PINNED_MODELS_STORAGE_KEY) {
        cachedPinRaw = undefined;
        for (const cb of pinListeners) cb();
      }
    });
  }
  return () => { pinListeners.delete(listener); };
}

function usePinnedModels(): readonly string[] {
  return React.useSyncExternalStore(subscribePinnedModels, readPinnedSnapshot, () => EMPTY_PINS);
}

// ---- Spec card metadata helpers (strictly factual, never fabricated) ----

interface ResolvedModelPrice {
  readonly input?: number;
  readonly output?: number;
  readonly cacheRead?: number;
  readonly longContextTier?: {
    readonly fromTokens: number;
    readonly input?: number;
    readonly output?: number;
  };
}

function parseBracketContextTokens(modelId: string): number | undefined {
  const match = modelId.match(/\[(\d+(?:\.\d+)?)([km])\]$/i);
  if (!match) return undefined;
  const amount = Number(match[1]);
  if (!Number.isFinite(amount) || amount <= 0) return undefined;
  const unit = match[2].toLowerCase();
  return Math.round(amount * (unit === 'm' ? 1_000_000 : 1_000));
}

function finiteNonNeg(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : undefined;
}

function positiveInt(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? Math.round(value) : undefined;
}

function stripContextSuffix(modelId: string): string {
  return modelId.replace(/\[[^\]]+\]$/, '');
}

function formatModelContext(tokens: number): string {
  if (tokens >= 1_048_576 && tokens % 1_048_576 === 0) return `${tokens / 1_048_576}M`;
  if (tokens >= 1_000_000 && tokens % 100_000 === 0) {
    const millions = tokens / 1_000_000;
    return `${Number.isInteger(millions) ? millions : millions.toFixed(1).replace(/\.0$/, '')}M`;
  }
  if (tokens >= 1_000 && tokens % 1_000 === 0) return `${tokens / 1_000}K`;
  return formatContextWindow(tokens);
}

function formatUsdPerMillion(value: number): string {
  if (value === 0) return '$0';
  if (value < 0.1) return `$${value.toFixed(3).replace(/0+$/, '').replace(/\.$/, '')}`;
  return `$${value.toFixed(2)}`;
}

function resolveModelPrice(
  entry: ModelCatalogEntry | undefined,
  modelId: string,
  includeExtendedTier: boolean,
): ResolvedModelPrice | undefined {
  const baseId = stripContextSuffix(modelId);
  const reference = findModelPrice(modelId) ?? (baseId !== modelId ? findModelPrice(baseId) : undefined);
  const findExtendedTier = (baseInput: number | undefined, baseOutput: number | undefined): ResolvedModelPrice['longContextTier'] => {
    if (!includeExtendedTier || !reference?.tiers || reference.tiers.length < 2) return undefined;
    const upper = reference.tiers.find(tier =>
      tier.fromInputTokens > 0
      && (tier.input !== baseInput || tier.output !== baseOutput),
    );
    if (!upper) return undefined;
    const input = finiteNonNeg(upper.input);
    const output = finiteNonNeg(upper.output);
    if (input === undefined && output === undefined) return undefined;
    return { fromTokens: upper.fromInputTokens, input, output };
  };

  const pp = entry?.providerPrice;
  if (pp && typeof pp === 'object') {
    const currencyOk = pp.currency === undefined || pp.currency === 'USD';
    const unitOk = pp.unit === undefined || pp.unit === 'per_million_tokens';
    if (currencyOk && unitOk) {
      const input = finiteNonNeg(pp.input);
      const output = finiteNonNeg(pp.output);
      const cacheRead = finiteNonNeg(pp.cacheRead ?? pp.cache_read);
      if (input !== undefined || output !== undefined) {
        return { input, output, cacheRead, longContextTier: findExtendedTier(input, output) };
      }
    }
  }
  if (!reference) return undefined;
  const input = finiteNonNeg(reference.input);
  const output = finiteNonNeg(reference.output);
  const cacheRead = finiteNonNeg(reference.cacheRead);
  if (input === undefined && output === undefined) return undefined;
  return { input, output, cacheRead, longContextTier: findExtendedTier(input, output) };
}

const SPEC_CARD_WIDTH = 224;
const SPEC_CARD_GAP = 8;
const VIEWPORT_PADDING = 12;
const TITLEBAR_SAFE_TOP = 42;
const AUTO_REFRESH_DEBOUNCE_MS = 1_500;

interface SpecCardPosition {
  readonly side: 'right' | 'left';
  readonly left: number;
  readonly top: number;
  readonly positioned: boolean;
}

/**
 * A short annotation carried by a single row. Capability facts belong to the
 * model, so they are shown next to the model instead of behind a dialog that
 * interrupts an unrelated operation.
 */
export interface ModelPickerNote {
  /** Badge text rendered at the end of the row. */
  readonly label: string;
  /** Full explanation, surfaced as the row title. */
  readonly hint: string;
}

interface Props {
  readonly id?: string;
  readonly value: string;
  readonly catalog: readonly ModelCatalogEntry[];
  readonly onChange: (modelId: string) => void;
  readonly disabled?: boolean;
  /** Persist an explicitly emptied input for optional model selections. */
  readonly allowEmpty?: boolean;
  /**
   * Annotates a row without blocking it. A model that needs something enabled
   * stays selectable on purpose: choosing it is what offers to enable that
   * thing, so greying it out would leave the user with no way forward.
   */
  readonly noteFor?: (modelId: string) => ModelPickerNote | undefined;
  /** data attribute passthrough for parity with original markup */
  readonly dataAttr?: Record<string, string>;
  readonly placeholder?: string;
  readonly emptyLabel?: string;
  readonly footerActions?: readonly ChoiceFooterAction[];
  /** Refresh the underlying model catalog (renders inline inside search box and triggers on empty open). */
  readonly onRefresh?: () => void;
  /** Whether the underlying model catalog is currently refreshing. */
  readonly refreshing?: boolean;
  /** Selected service label used when an entry carries no real model vendor. */
  readonly fallbackVendor?: string;
}

/** Select from discovered models while retaining an explicitly saved selection. */
export const ModelPicker = React.memo(function ModelPicker({
  id,
  value,
  catalog,
  onChange,
  disabled,
  allowEmpty,
  noteFor,
  dataAttr,
  placeholder,
  emptyLabel,
  footerActions,
  onRefresh,
  refreshing = false,
  fallbackVendor,
}: Props): React.ReactElement {
  const lang = useLanguage();
  const pinnedIds = usePinnedModels();

  const [open, setOpen] = React.useState(false);
  const [query, setQuery] = React.useState('');
  const [highlightedId, setHighlightedId] = React.useState<string | null>(null);
  const [justPinnedId, setJustPinnedId] = React.useState<string | null>(null);
  const [cardPosition, setCardPosition] = React.useState<SpecCardPosition>({
    side: 'right',
    left: 0,
    top: 0,
    positioned: false,
  });

  const actions = React.useRef<Popover.Root.Actions | null>(null);
  const triggerRef = React.useRef<HTMLButtonElement | null>(null);
  const popupRef = React.useRef<HTMLDivElement | null>(null);
  const searchInputRef = React.useRef<HTMLInputElement | null>(null);
  const cardRef = React.useRef<HTMLElement | null>(null);
  const lockedCardSideRef = React.useRef<'left' | 'right' | null>(null);
  const optionElsRef = React.useRef(new Map<string, HTMLDivElement>());
  const suppressReturnFocus = React.useRef(false);
  const previouslyOpen = React.useRef(false);
  const autoRefreshAtRef = React.useRef(0);
  const pinFlashTimerRef = React.useRef<ReturnType<typeof setTimeout> | null>(null);
  const listFadeRef = useScrollFadeRef('y', 18, 22);

  // Reset auto-refresh debounce once a non-empty catalog arrives.
  React.useEffect(() => {
    if (catalog.length > 0) autoRefreshAtRef.current = 0;
  }, [catalog.length]);

  const closeMenu = React.useCallback(() => {
    setOpen(false);
    setQuery('');
    setHighlightedId(null);
    lockedCardSideRef.current = null;
  }, []);

  // Close gracefully if the picker becomes disabled while open.
  React.useEffect(() => {
    if (disabled && open) closeMenu();
  }, [closeMenu, disabled, open]);

  // Clean up pin highlight timer on unmount.
  React.useEffect(() => () => {
    if (pinFlashTimerRef.current) clearTimeout(pinFlashTimerRef.current);
  }, []);

  // Keep a short fallback unmount so inactive WebKit windows still release
  // pointer/focus capture even if transitionend never fires, while letting
  // normal closes play their exit transition.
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

  const entryById = React.useMemo(
    () => new Map(catalog.map(model => [model.id, model] as const)),
    [catalog],
  );
  const sorted = React.useMemo(() => selectableModelIds(catalog), [catalog]);
  const selectedEntry = value ? entryById.get(value) : undefined;
  const unavailable = !!selectedEntry && isUnavailableModel(selectedEntry);
  const nonConversational = isNonConversationalModel(selectedEntry ?? { id: value });

  const baseChoices = React.useMemo(() => (
    [...new Set(value && !unavailable && !nonConversational && !sorted.includes(value) ? [value, ...sorted] : sorted)]
  ), [value, unavailable, nonConversational, sorted]);

  const showSearch = baseChoices.length > 0 || !!onRefresh;
  const normalizedQuery = query.trim().toLowerCase();

  const resolvedFallbackVendor = fallbackVendor?.trim() || undefined;

  const { showEmptyOption, pinnedChoices, regularChoices, visibleIds } = React.useMemo(() => {
    const emptyText = t('使用默认模型');
    const includeEmpty = Boolean(allowEmpty) && (!normalizedQuery || emptyText.toLowerCase().includes(normalizedQuery));
    const matched = normalizedQuery
      ? baseChoices.filter(mid => {
          if (mid.toLowerCase().includes(normalizedQuery)) return true;
          const entry = entryById.get(mid);
          if (entry?.vendor && entry.vendor.toLowerCase().includes(normalizedQuery)) return true;
          const localizedVendor = (entry?.configuredFallback && resolvedFallbackVendor)
            ? resolvedFallbackVendor
            : (displayVendor(entry?.vendor) ?? resolvedFallbackVendor);
          if (localizedVendor && localizedVendor.toLowerCase().includes(normalizedQuery)) return true;
          if (entry?.displayName && entry.displayName.toLowerCase().includes(normalizedQuery)) return true;
          return false;
        })
      : baseChoices;

    const pinOrder = new Map(pinnedIds.map((pid, idx) => [pid, idx]));
    const pinned: string[] = [];
    const regular: string[] = [];
    for (const mid of matched) {
      if (pinOrder.has(mid)) pinned.push(mid);
      else regular.push(mid);
    }
    pinned.sort((a, b) => (pinOrder.get(a) ?? 0) - (pinOrder.get(b) ?? 0));

    return {
      showEmptyOption: includeEmpty,
      pinnedChoices: pinned,
      regularChoices: regular,
      visibleIds: [...(includeEmpty ? [''] : []), ...pinned, ...regular],
    };
  }, [allowEmpty, baseChoices, entryById, normalizedQuery, pinnedIds, resolvedFallbackVendor, lang]);

  // Keep highlighted option valid whenever open or filtered results change.
  React.useEffect(() => {
    if (!open) return;
    setHighlightedId(prev => {
      if (prev !== null && visibleIds.includes(prev)) return prev;
      if (value && visibleIds.includes(value)) return value;
      return visibleIds[0] ?? null;
    });
  }, [open, visibleIds, value]);

  // Ensure Escape closes the dropdown even if focus is outside the popup (e.g. in jsdom tests).
  React.useEffect(() => {
    if (!open) return undefined;
    const onDocumentKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeMenu();
      }
    };
    document.addEventListener('keydown', onDocumentKeyDown);
    return () => document.removeEventListener('keydown', onDocumentKeyDown);
  }, [closeMenu, open]);

  // Scroll the selected row into view when the menu opens.
  React.useEffect(() => {
    if (!open || !value) return undefined;
    if (typeof requestAnimationFrame !== 'function') return undefined;
    const frame = requestAnimationFrame(() => {
      const row = optionElsRef.current.get(value);
      if (row && typeof row.scrollIntoView === 'function') {
        row.scrollIntoView({ block: 'nearest' });
      }
    });
    return () => { if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame); };
    // Only run on open transitions for the current selection.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const handleOpenChange = React.useCallback((next: boolean) => {
    if (next) {
      if (disabled) return;
      suppressReturnFocus.current = false;
      setQuery('');
      setJustPinnedId(null);
      const firstUnfiltered = allowEmpty
        ? ''
        : (pinnedIds.find(pid => baseChoices.includes(pid)) ?? baseChoices[0] ?? null);
      const initialHighlight = value && baseChoices.includes(value) ? value : firstUnfiltered;
      setHighlightedId(initialHighlight);
      setOpen(true);

      // Smart auto-refresh when opening an empty catalog (debounced to prevent loops).
      if (catalog.length === 0 && onRefresh && !refreshing) {
        const now = Date.now();
        if (now - autoRefreshAtRef.current >= AUTO_REFRESH_DEBOUNCE_MS) {
          autoRefreshAtRef.current = now;
          onRefresh();
        }
      }
    } else {
      closeMenu();
    }
  }, [allowEmpty, baseChoices, catalog.length, closeMenu, disabled, onRefresh, pinnedIds, refreshing, value]);

  const handleSelect = React.useCallback((modelId: string) => {
    closeMenu();
    onChange(modelId);
  }, [closeMenu, onChange]);

  const handleTogglePin = React.useCallback((modelId: string) => {
    togglePinnedModel(modelId);
    setHighlightedId(modelId);
    setJustPinnedId(modelId);
    if (pinFlashTimerRef.current) clearTimeout(pinFlashTimerRef.current);
    pinFlashTimerRef.current = setTimeout(() => {
      setJustPinnedId(prev => (prev === modelId ? null : prev));
    }, 420);
    searchInputRef.current?.focus({ preventScroll: true });
  }, []);

  const moveHighlight = React.useCallback((direction: 1 | -1) => {
    if (!visibleIds.length) return;
    setHighlightedId(prev => {
      const currentIdx = prev === null ? -1 : visibleIds.indexOf(prev);
      const nextIdx = direction === 1
        ? (currentIdx < 0 ? 0 : (currentIdx + 1) % visibleIds.length)
        : (currentIdx <= 0 ? visibleIds.length - 1 : currentIdx - 1);
      const nextId = visibleIds[nextIdx] ?? null;
      if (nextId !== null) {
        const row = optionElsRef.current.get(nextId);
        if (row && typeof row.scrollIntoView === 'function') {
          row.scrollIntoView({ block: 'nearest' });
        }
      }
      return nextId;
    });
  }, [visibleIds]);

  const handleTriggerKeyDown = React.useCallback((event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (!open && !disabled && event.key === 'ArrowDown') {
      event.preventDefault();
      handleOpenChange(true);
    }
  }, [disabled, handleOpenChange, open]);

  const handlePopupKeyDown = React.useCallback((event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault();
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
      const target = event.target as HTMLElement | null;
      if (target && target.tagName === 'BUTTON') return;
      if (highlightedId !== null && visibleIds.includes(highlightedId)) {
        event.preventDefault();
        handleSelect(highlightedId);
      }
      return;
    }
    if (event.altKey && event.key.toLowerCase() === 'p' && highlightedId) {
      event.preventDefault();
      handleTogglePin(highlightedId);
    }
  }, [closeMenu, handleSelect, handleTogglePin, highlightedId, moveHighlight, visibleIds]);

  // ---- Highlighted model companion spec data ----

  const specData = React.useMemo(() => {
    if (!open || !highlightedId || !visibleIds.includes(highlightedId)) return null;
    const entry = entryById.get(highlightedId);
    const vendor = (entry?.configuredFallback && resolvedFallbackVendor)
      ? resolvedFallbackVendor
      : (displayVendor(entry?.vendor) ?? resolvedFallbackVendor);
    const baseCapacityTokens = positiveInt(entry?.contextWindow)
      ?? positiveInt(entry?.recommendedContextWindow)
      ?? positiveInt(entry?.maxInputTokens);
    const bracketTokens = parseBracketContextTokens(highlightedId);
    const explicitVariantTokens = positiveInt(entry?.variantContextWindow) ?? bracketTokens;
    const hasExtendedSibling = entryById.has(`${highlightedId}[1m]`) || entryById.has(`${highlightedId}[1M]`);
    const variantRole: ModelCatalogEntry['variantContextRole'] = entry?.variantContextRole
      ?? (bracketTokens !== undefined && bracketTokens >= 1_000_000
        ? 'extended'
        : hasExtendedSibling
          ? 'recommended'
          : undefined);
    const contextTokens = explicitVariantTokens ?? baseCapacityTokens;
    const contextLabel = contextTokens !== undefined ? formatModelContext(contextTokens) : undefined;

    const capabilities: Array<{ key: 'vision' | 'reasoning' | 'tools'; label: string }> = [];
    if (entry?.vision === true) capabilities.push({ key: 'vision', label: t('视觉') });
    if (entry?.reasoning === true) capabilities.push({ key: 'reasoning', label: t('推理') });
    if (entry?.toolCalling === true) capabilities.push({ key: 'tools', label: t('工具') });

    const hasRoute = Boolean(noteFor);
    const note = noteFor?.(highlightedId);
    const routeLabel = !note
      ? t('直连')
      : note.label === t('需 Trace') || note.label === 'Trace'
        ? t('本地代理')
        : note.label;
    const price = resolveModelPrice(entry, highlightedId, variantRole === 'extended');

    const hasSpecGrid = Boolean(contextLabel || capabilities.length > 0 || hasRoute);
    const hasPrice = Boolean(price && (price.input !== undefined || price.output !== undefined));
    if (!vendor && !hasSpecGrid && !hasPrice) return null;

    return {
      modelId: highlightedId,
      vendor,
      contextLabel,
      variantRole,
      capabilities,
      hasRoute,
      routeLabel,
      routeAccent: Boolean(note),
      price: hasPrice ? price : undefined,
      hasSpecGrid,
    };
  }, [entryById, highlightedId, noteFor, open, resolvedFallbackVendor, visibleIds, lang]);

  // Measure popup bounds and position companion spec card without ever overlapping the dropdown.
  const updateCardPosition = React.useCallback((allowSideReset = false) => {
    const popupEl = popupRef.current;
    if (!popupEl || typeof popupEl.getBoundingClientRect !== 'function') return;
    const rect = popupEl.getBoundingClientRect();
    if (!rect || (rect.width === 0 && rect.height === 0)) {
      setCardPosition(prev => (prev.positioned ? { side: 'left', left: 0, top: 0, positioned: false } : prev));
      return;
    }
    const vw = typeof window !== 'undefined' ? window.innerWidth : 0;
    const vh = typeof window !== 'undefined' ? window.innerHeight : 0;
    const rightSpace = vw - rect.right - VIEWPORT_PADDING;
    const leftSpace = rect.left - VIEWPORT_PADDING;
    const cardNeed = SPEC_CARD_WIDTH + SPEC_CARD_GAP;

    if (vw > 0 && rightSpace < cardNeed && leftSpace < cardNeed) {
      // Viewport is too narrow for a side-by-side spec card; hide rather than cover the option list.
      setCardPosition(prev => (prev.positioned ? { ...prev, positioned: false } : prev));
      return;
    }

    if (allowSideReset) lockedCardSideRef.current = null;
    let side = lockedCardSideRef.current;
    if (side === 'left' && vw > 0 && leftSpace < cardNeed) side = null;
    if (side === 'right' && vw > 0 && rightSpace < cardNeed) side = null;
    if (!side) {
      if (leftSpace >= cardNeed && rightSpace < cardNeed) side = 'left';
      else if (rightSpace >= cardNeed && leftSpace < cardNeed) side = 'right';
      else side = leftSpace > rightSpace ? 'left' : 'right';
      lockedCardSideRef.current = side;
    }

    const rawLeft = side === 'right'
      ? rect.right + SPEC_CARD_GAP
      : rect.left - SPEC_CARD_GAP - SPEC_CARD_WIDTH;
    const left = vw > 0
      ? Math.round(Math.max(VIEWPORT_PADDING, Math.min(rawLeft, vw - SPEC_CARD_WIDTH - VIEWPORT_PADDING)))
      : Math.round(rawLeft);

    const cardH = cardRef.current?.offsetHeight || 220;
    const maxTop = vh > 0 ? Math.max(TITLEBAR_SAFE_TOP, vh - cardH - VIEWPORT_PADDING) : rect.top;
    const top = vh > 0
      ? Math.round(Math.max(TITLEBAR_SAFE_TOP, Math.min(rect.top, maxTop)))
      : Math.round(rect.top);

    setCardPosition(prev => (
      prev.side === side && prev.left === left && prev.top === top && prev.positioned
        ? prev
        : { side, left, top, positioned: true }
    ));
  }, []);

  React.useLayoutEffect(() => {
    if (!open || !specData) return undefined;
    updateCardPosition();
    let frame = 0;
    if (typeof requestAnimationFrame === 'function') {
      frame = requestAnimationFrame(() => updateCardPosition());
    }
    const popupEl = popupRef.current;
    const handleResize = () => updateCardPosition(true);
    const handleScroll = () => updateCardPosition(false);
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(() => updateCardPosition(false)) : null;
    if (popupEl && ro) ro.observe(popupEl);
    if (cardRef.current && ro) ro.observe(cardRef.current);
    window.addEventListener('resize', handleResize);
    window.addEventListener('scroll', handleScroll, true);
    return () => {
      if (frame && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame);
      ro?.disconnect();
      window.removeEventListener('resize', handleResize);
      window.removeEventListener('scroll', handleScroll, true);
    };
  }, [open, specData, visibleIds.length, updateCardPosition]);

  // ---- Trigger label (pure, zero status checkmarks or badges) ----

  const selectedNote = value && !unavailable && !nonConversational ? noteFor?.(value) : undefined;
  const triggerHint = selectedNote?.hint;
  const triggerContent: React.ReactNode = value
    ? (unavailable
        ? (
          <span className="model-choice-content">
            <span className="model-option-id">{value}</span>
            <span className="model-note-badge ml-auto font-sans">{t('已下线')}</span>
          </span>
        )
        : nonConversational
          ? <span className="model-option-id">{value}</span>
          : (
            <span className="model-choice-content">
              <span className="model-option-id">{value}</span>
              {selectedNote && <span className="model-note-badge ml-auto font-sans">{selectedNote.label}</span>}
            </span>
          ))
    : (placeholder ?? t('选择模型'));

  const hasFooter = !!footerActions?.length;
  const pinSet = React.useMemo(() => new Set(pinnedIds), [pinnedIds]);

  const renderOption = (mid: string): React.ReactElement => {
    const isSelected = mid === value;
    const isHighlighted = mid === highlightedId;
    const isPinned = pinSet.has(mid);
    const note = noteFor?.(mid);
    return (
      <div
        key={mid}
        ref={node => {
          if (node) optionElsRef.current.set(mid, node);
          else optionElsRef.current.delete(mid);
        }}
        role="option"
        aria-selected={isSelected}
        data-model-id={mid}
        data-highlighted={isHighlighted ? 'true' : undefined}
        data-just-pinned={justPinnedId === mid ? 'true' : undefined}
        className="model-picker-option"
        title={note?.hint}
        onPointerEnter={() => setHighlightedId(mid)}
        onPointerMove={() => { if (highlightedId !== mid) setHighlightedId(mid); }}
        onClick={() => handleSelect(mid)}
      >
        <span className="model-picker-check" aria-hidden="true">
          {isSelected && <Check size={14} aria-hidden="true" />}
        </span>
        <span className="model-choice-content">
          <span className="model-option-id">{mid}</span>
          {note && <span className="model-note-badge ml-auto font-sans">{note.label}</span>}
        </span>
        <button
          type="button"
          className="model-picker-pin-btn"
          aria-pressed={isPinned}
          aria-label={isPinned ? t('取消置顶 {0}', mid) : t('置顶 {0}', mid)}
          title={isPinned ? t('取消置顶') : t('置顶')}
          tabIndex={-1}
          onPointerDown={e => { e.preventDefault(); e.stopPropagation(); }}
          onMouseDown={e => { e.preventDefault(); e.stopPropagation(); }}
          onClick={e => { e.preventDefault(); e.stopPropagation(); handleTogglePin(mid); }}
        >
          <Pin size={13} strokeWidth={isPinned ? 1.7 : 1.85} fill={isPinned ? 'currentColor' : 'none'} aria-hidden="true" />
        </button>
      </div>
    );
  };

  const companionCard = open && specData && typeof document !== 'undefined' && document.body
    ? createPortal(
      <aside
        ref={cardRef}
        className="model-spec-card"
        data-side={cardPosition.side}
        data-visible={cardPosition.positioned ? 'true' : 'false'}
        style={{ left: `${cardPosition.left}px`, top: `${cardPosition.top}px` }}
        aria-live="polite"
      >
        <div className="model-spec-head">
          <div className="model-spec-model">{specData.modelId}</div>
          {specData.vendor && <div className="model-spec-vendor">{specData.vendor}</div>}
        </div>

        {specData.hasSpecGrid && (
          <div className="model-spec-section">
            <div className="model-spec-grid">
              {specData.contextLabel && (
                <>
                  <span className="model-spec-key">{t('上下文')}</span>
                  <span className={`model-spec-val mono${specData.variantRole === 'extended' ? ' is-trace' : ''}`}>
                    {specData.contextLabel}
                  </span>
                </>
              )}
              {specData.capabilities.length > 0 && (
                <>
                  <span className="model-spec-key">{t('能力')}</span>
                  <div className="model-spec-caps">
                    {specData.capabilities.map(cap => (
                      <span key={cap.key} className="model-spec-cap">
                        {cap.key === 'vision'
                          ? <Eye size={12} aria-hidden="true" />
                          : cap.key === 'reasoning'
                            ? <Lightbulb size={12} aria-hidden="true" />
                            : <Wrench size={12} aria-hidden="true" />}
                        <span>{cap.label}</span>
                      </span>
                    ))}
                  </div>
                </>
              )}
              {specData.hasRoute && (
                <>
                  <span className="model-spec-key">{t('路由')}</span>
                  <span className={`model-spec-val${specData.routeAccent ? ' is-trace' : ''}`}>
                    {specData.routeLabel}
                  </span>
                </>
              )}
            </div>
          </div>
        )}

        {specData.price && (
          <div className="model-spec-price-grid">
              {specData.price.input !== undefined && (
                <>
                  <span className="model-spec-key">{t('输入')}</span>
                  <span className="model-spec-val mono">
                    {formatUsdPerMillion(specData.price.input)}{' '}
                    <span className="model-spec-unit">/ M</span>
                  </span>
                </>
              )}
              {specData.price.output !== undefined && (
                <>
                  <span className="model-spec-key">{t('输出')}</span>
                  <span className="model-spec-val mono">
                    {formatUsdPerMillion(specData.price.output)}{' '}
                    <span className="model-spec-unit">/ M</span>
                  </span>
                </>
              )}
              {specData.price.cacheRead !== undefined && (
                <>
                  <span className="model-spec-key">{t('缓存读')}</span>
                  <span className="model-spec-val mono">
                    {formatUsdPerMillion(specData.price.cacheRead)}{' '}
                    <span className="model-spec-unit">/ M</span>
                  </span>
                </>
              )}
              {specData.price.longContextTier && (
                <>
                  <span className="model-spec-key">
                    {t('超 {0}', formatModelContext(specData.price.longContextTier.fromTokens))}
                  </span>
                  <span className="model-spec-val mono">
                    {specData.price.longContextTier.input !== undefined
                      ? formatUsdPerMillion(specData.price.longContextTier.input)
                      : '—'}
                    <span className="model-spec-unit"> / </span>
                    {specData.price.longContextTier.output !== undefined
                      ? formatUsdPerMillion(specData.price.longContextTier.output)
                      : '—'}
                  </span>
                </>
              )}
            </div>
        )}
      </aside>,
      document.body,
    )
    : null;

  return (
    <div {...dataAttr} data-value={value} className="xwx-combobox">
      <Popover.Root open={open} onOpenChange={handleOpenChange} actionsRef={actions}>
        <Popover.Trigger
          ref={triggerRef}
          id={id}
          type="button"
          disabled={disabled}
          className="xwx-choice-trigger"
          aria-label={t('选择模型')}
          aria-haspopup="listbox"
          title={triggerHint}
          onKeyDown={handleTriggerKeyDown}
        >
          <span className="xwx-choice-value">{triggerContent}</span>
          <span className="xwx-choice-icon" aria-hidden="true">
            <ChevronDown className="size-4" aria-hidden="true" />
          </span>
        </Popover.Trigger>

        <Popover.Portal>
          <Popover.Positioner
            className="xwx-choice-positioner model-choice-positioner"
            side="bottom"
            align="end"
            sideOffset={4}
            collisionPadding={{ top: 41, right: 5, bottom: 5, left: 5 }}
            collisionAvoidance={{ side: 'flip', align: 'shift', fallbackAxisSide: 'none' }}
          >
            <Popover.Popup
              ref={popupRef}
              className={`xwx-combobox-popup xwx-choice-popup model-picker-popup${hasFooter ? ' has-footer' : ''}`}
              aria-label={t('选择模型')}
              initialFocus={() => searchInputRef.current ?? true}
              finalFocus={() => !suppressReturnFocus.current}
              onKeyDown={handlePopupKeyDown}
            >
              {showSearch && (
                <div className="model-picker-search-wrap">
                  <div className="model-picker-search-box">
                    <input
                      ref={searchInputRef}
                      type="text"
                      className="model-picker-search-input"
                      value={query}
                      placeholder={t('搜索模型或厂商')}
                      aria-label={t('搜索模型或厂商')}
                      autoComplete="off"
                      spellCheck={false}
                      onChange={e => setQuery(e.currentTarget.value)}
                    />
                    {query.length > 0 && (
                      <button
                        type="button"
                        className="model-picker-search-action model-picker-search-clear"
                        aria-label={t('清空搜索')}
                        title={t('清空搜索')}
                        tabIndex={-1}
                        onPointerDown={e => { e.preventDefault(); e.stopPropagation(); }}
                        onMouseDown={e => { e.preventDefault(); e.stopPropagation(); }}
                        onClick={e => {
                          e.stopPropagation();
                          setQuery('');
                          searchInputRef.current?.focus({ preventScroll: true });
                        }}
                      >
                        <X size={12} aria-hidden="true" />
                      </button>
                    )}
                    {onRefresh && (
                      <button
                        type="button"
                        className={`model-picker-search-action model-picker-refresh-btn${refreshing ? ' is-refreshing' : ''}`}
                        title={t('刷新模型列表')}
                        aria-label={t('刷新模型列表')}
                        aria-busy={refreshing || undefined}
                        disabled={refreshing}
                        tabIndex={-1}
                        onPointerDown={e => { e.preventDefault(); e.stopPropagation(); }}
                        onMouseDown={e => { e.preventDefault(); e.stopPropagation(); }}
                        onClick={e => {
                          e.stopPropagation();
                          if (!refreshing) onRefresh();
                          searchInputRef.current?.focus({ preventScroll: true });
                        }}
                      >
                        <RefreshCw size={14} aria-hidden="true" />
                      </button>
                    )}
                  </div>
                </div>
              )}

              <div
                ref={listFadeRef}
                className="xwx-choice-list model-picker-list"
                role="listbox"
                aria-label={t('选择模型')}
              >
                {showEmptyOption && (
                  <div
                    key="__empty__"
                    ref={node => {
                      if (node) optionElsRef.current.set('', node);
                      else optionElsRef.current.delete('');
                    }}
                    role="option"
                    aria-selected={value === ''}
                    data-model-id=""
                    data-highlighted={highlightedId === '' ? 'true' : undefined}
                    className="model-picker-option model-picker-option-default"
                    onPointerEnter={() => setHighlightedId('')}
                    onPointerMove={() => { if (highlightedId !== '') setHighlightedId(''); }}
                    onClick={() => handleSelect('')}
                  >
                    <span className="model-picker-check" aria-hidden="true">
                      {value === '' && <Check size={14} aria-hidden="true" />}
                    </span>
                    <span className="model-choice-content">
                      <span className="model-option-id font-sans">{t('使用默认模型')}</span>
                    </span>
                  </div>
                )}

                {pinnedChoices.map(renderOption)}
                {pinnedChoices.length > 0 && regularChoices.length > 0 && (
                  <div className="model-picker-divider" role="separator" />
                )}
                {regularChoices.map(renderOption)}

                {visibleIds.length === 0 && (
                  <div className="xwx-choice-empty">
                    {normalizedQuery ? t('没有匹配项') : (emptyLabel ?? t('暂无可用模型'))}
                  </div>
                )}
              </div>

              {hasFooter && (
                <div className="xwx-choice-footer">
                  {footerActions!.map((action, index) => (
                    <button
                      key={action.id ?? index}
                      type="button"
                      className="xwx-choice-footer-action"
                      data-choice-action={action.id}
                      title={action.hint}
                      onClick={() => {
                        suppressReturnFocus.current = true;
                        closeMenu();
                        action.onClick(triggerRef.current);
                      }}
                    >
                      <span className="xwx-choice-footer-icon" aria-hidden="true">{action.icon}</span>
                      <span className="xwx-choice-footer-label">{action.label}</span>
                    </button>
                  ))}
                </div>
              )}
            </Popover.Popup>
          </Popover.Positioner>
        </Popover.Portal>
      </Popover.Root>
      {companionCard}
    </div>
  );
});
