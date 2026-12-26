import * as React from 'react';
import { FileText, LoaderCircle, Table2, X } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import { useBridge } from '@/bridge/store';
import { showToast } from '@/lib/toast';
import { useDisclosureMotion } from '@/lib/motion';
import { normalizeErrorMessage } from '../../../shared/errors';
import type {
  FeishuAuthStatus,
  FeishuDiagnoseItem,
  FeishuExportBatchResult,
  FeishuExportConfig,
  FeishuExportProgress,
  FeishuRootExportResult,
} from '../types';

export type FeishuVlmScope = 'whiteboards' | 'all';

interface Props {
  readonly visible: boolean;
  readonly config: FeishuExportConfig;
  readonly onPatchConfig: (patch: Partial<FeishuExportConfig>) => Promise<FeishuExportConfig | null>;
  readonly initialLinks?: string;
  readonly initialLinksHtml?: string;
  readonly onConsumeInitialLinks?: () => void;
  readonly providerId: string | null;
  readonly modelId: string;
  readonly vlmScope: FeishuVlmScope;
  readonly authStatus: FeishuAuthStatus | null;
  readonly onAuthStatusChange: (status: FeishuAuthStatus | null) => void;
  readonly onRunningChange: (running: boolean) => void;
}

type ItemStatus = 'waiting' | 'running' | 'ok' | 'warn' | 'error';

interface DraftSourceItem {
  readonly source: string;
  readonly title: string;
  readonly kind: string;
  readonly status: 'idle' | 'resolving' | 'ready' | 'error';
  readonly error?: string;
}

interface ExportRow {
  readonly source: string;
  readonly title: string;
  readonly kind: string;
  readonly status: ItemStatus;
  readonly detail: string;
  readonly exportedDocs: number;
  readonly imgIndex: number;
  readonly imgTotal: number;
  readonly outputPath: string;
  readonly outputDir: string;
  readonly result: FeishuRootExportResult | null;
}

interface FeishuRecentExport {
  readonly source: string;
  readonly title: string;
  readonly kind: string;
  readonly outputPath: string;
  readonly exportedAt: number;
}

export const FEISHU_PASTE_EVENT = 'xwxdeck:feishu-paste-links';

export interface FeishuPastePayload {
  readonly id: number;
  readonly text: string;
  readonly html?: string;
  readonly at: number;
}

const FEISHU_RECENT_EXPORTS_KEY = 'xwxdeck.feishuRecentExports';
const MAX_RECENT_EXPORTS = 6;
const COPY_FLASH_MS = 1500;

const URL_IN_TEXT_RE = /https?(?:%3[Aa]%2[Ff]%2[Ff]|:\/\/)[^\s\u3000,，、;；)"'<>\]】》]+/g;
const MARKDOWN_LINK_RE = /\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g;
const SPLIT_SEPARATORS_RE = /[\r\n\s\u3000,，、;；]+/u;
const LEADING_TRIM_RE = /^[-*•·([<"'《【\s]+/u;
const TRAILING_TRIM_RE = /[,，、;；。)\]>"'》】\s]+$/u;

const EMPTY_PLACEHOLDER = '粘贴飞书文档、知识库或表格链接，支持空格、逗号或换行分隔';
const CONTINUE_PLACEHOLDER = '继续粘贴链接';

function cleanError(error: unknown, fallback = '操作失败'): string {
  return normalizeErrorMessage(error) || fallback;
}

export function isFeishuSourceText(raw: string): boolean {
  return /https?:\/\/[^\s)]+\.(?:feishu\.cn|larksuite\.com)\/(?:wiki|docx|sheets|base)\//i.test(raw);
}

function inferKindFromSource(source: string): string {
  const match = source.match(/\/(wiki|docx|sheets|base)\//i);
  const raw = match?.[1]?.toLowerCase() || '';
  if (raw === 'sheets') return 'sheet';
  if (raw === 'base') return 'bitable';
  return raw || 'wiki';
}

function cleanCandidateUrl(raw: string): string {
  const trimmed = raw.trim().replace(LEADING_TRIM_RE, '').replace(TRAILING_TRIM_RE, '').trim();
  if (/^https?%3a%2f%2f/i.test(trimmed)) {
    try {
      return decodeURIComponent(trimmed);
    } catch {
      return trimmed;
    }
  }
  return trimmed;
}

function shortFallbackLabel(source: string): string {
  try {
    const u = new URL(source);
    const parts = u.pathname.split('/').filter(Boolean);
    if (parts.length >= 2) return `${parts[0]}/${parts[1]}`;
  } catch { /* keep raw */ }
  return source;
}

interface ParsedEntry {
  readonly source: string;
  readonly hintedTitle: string;
}

function extractHtmlLinkTitles(html: string): Map<string, string> {
  const map = new Map<string, string>();
  if (!html || typeof DOMParser === 'undefined') return map;
  try {
    const doc = new DOMParser().parseFromString(html, 'text/html');
    for (const anchor of doc.querySelectorAll('a[href]')) {
      const href = cleanCandidateUrl(anchor.getAttribute('href') || '');
      const text = (anchor.textContent || '').trim();
      if (href && text && !/^https?:\/\//i.test(text) && text !== href) {
        map.set(href, text);
      }
    }
  } catch { /* ignore malformed clipboard HTML */ }
  return map;
}

export function parseInputLinksWithHints(raw: string, html = ''): readonly ParsedEntry[] {
  const titleHints = extractHtmlLinkTitles(html);
  for (const match of raw.matchAll(MARKDOWN_LINK_RE)) {
    const label = (match[1] || '').trim();
    const url = cleanCandidateUrl(match[2] || '');
    if (url && label && !/^https?:\/\//i.test(label) && !titleHints.has(url)) {
      titleHints.set(url, label);
    }
  }

  const out: ParsedEntry[] = [];
  const seen = new Set<string>();
  const push = (candidate: string) => {
    const source = cleanCandidateUrl(candidate);
    if (!source || seen.has(source)) return;
    seen.add(source);
    out.push({ source, hintedTitle: titleHints.get(source) || '' });
  };

  for (const segment of raw.split(SPLIT_SEPARATORS_RE)) {
    const trimmed = segment.trim();
    if (!trimmed) continue;
    const urls = trimmed.match(URL_IN_TEXT_RE);
    if (urls && urls.length > 0) {
      for (const u of urls) push(u);
    } else {
      push(trimmed);
    }
  }
  return out;
}

function formatSummaryDetail(res: FeishuRootExportResult): string {
  if (!res.ok) return res.error || '导出失败';
  return '已完成';
}

function loadRecentExports(): readonly FeishuRecentExport[] {
  try {
    const raw = localStorage.getItem(FEISHU_RECENT_EXPORTS_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const seen = new Set<string>();
    const out: FeishuRecentExport[] = [];
    for (const item of parsed) {
      if (!item || typeof item !== 'object') continue;
      const source = typeof item.source === 'string' ? item.source.trim() : '';
      const outputPath = typeof item.outputPath === 'string' ? item.outputPath.trim() : '';
      if (!source || !outputPath || seen.has(source)) continue;
      seen.add(source);
      const title = typeof item.title === 'string' && item.title.trim()
        ? item.title.trim()
        : shortFallbackLabel(source);
      const kind = typeof item.kind === 'string' && item.kind.trim()
        ? item.kind.trim()
        : inferKindFromSource(source);
      const exportedAt = typeof item.exportedAt === 'number' && Number.isFinite(item.exportedAt)
        ? item.exportedAt
        : Date.now();
      out.push({ source, title, kind, outputPath, exportedAt });
      if (out.length >= MAX_RECENT_EXPORTS) break;
    }
    return out;
  } catch {
    return [];
  }
}

function saveRecentExports(items: readonly FeishuRecentExport[]): void {
  try {
    localStorage.setItem(FEISHU_RECENT_EXPORTS_KEY, JSON.stringify(items.slice(0, MAX_RECENT_EXPORTS)));
  } catch {
    // Ignore storage quota or sandbox failures.
  }
}

function mergeRecentExports(
  prev: readonly FeishuRecentExport[],
  additions: readonly FeishuRecentExport[],
): readonly FeishuRecentExport[] {
  if (!additions.length) return prev;
  const addedSources = new Set(additions.map(item => item.source));
  const dedupedAdditions: FeishuRecentExport[] = [];
  const seenAdded = new Set<string>();
  for (const item of additions) {
    if (!item.source || !item.outputPath || seenAdded.has(item.source)) continue;
    seenAdded.add(item.source);
    dedupedAdditions.push(item);
  }
  const rest = prev.filter(item => !addedSources.has(item.source));
  return [...dedupedAdditions, ...rest].slice(0, MAX_RECENT_EXPORTS);
}

function formatRelativeTime(exportedAt: number, nowMs: number): string {
  const diff = Math.max(0, nowMs - exportedAt);
  if (diff < 60_000) return '刚刚';
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)} 分钟前`;
  if (diff < 86_400_000) return `${Math.floor(diff / 3_600_000)} 小时前`;
  if (diff < 2 * 86_400_000) return '昨天';
  if (diff < 7 * 86_400_000) return `${Math.floor(diff / 86_400_000)} 天前`;
  const d = new Date(exportedAt);
  const nowDate = new Date(nowMs);
  const month = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  if (d.getFullYear() !== nowDate.getFullYear()) {
    return `${d.getFullYear()}-${month}-${day}`;
  }
  return `${month}-${day}`;
}

export async function copyTextToClipboard(
  apiCopyText: ((value: string) => Promise<void>) | undefined,
  value: string,
): Promise<{ readonly ok: boolean; readonly error?: unknown }> {
  let lastError: unknown;
  if (typeof apiCopyText === 'function') {
    try {
      await apiCopyText(value);
      return { ok: true };
    } catch (error) {
      lastError = error;
    }
  }
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(value);
      return { ok: true };
    } catch (error) {
      lastError = error;
    }
  }
  if (typeof document !== 'undefined' && document.body) {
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
    try {
      if (document.execCommand('copy')) {
        return { ok: true };
      }
    } catch (error) {
      lastError = error;
    } finally {
      document.body.removeChild(textarea);
    }
  }
  return { ok: false, error: lastError };
}

export function FeishuExportPanel({
  visible,
  config,
  onPatchConfig,
  initialLinks,
  initialLinksHtml,
  onConsumeInitialLinks,
  providerId,
  modelId,
  vlmScope,
  authStatus,
  onAuthStatusChange,
  onRunningChange,
}: Props): React.ReactElement {
  const bridge = useBridge();
  const [draftItems, setDraftItems] = React.useState<readonly DraftSourceItem[]>([]);
  const [draftText, setDraftText] = React.useState('');
  const [recentExports, setRecentExports] = React.useState<readonly FeishuRecentExport[]>(() => loadRecentExports());
  const [nowTick, setNowTick] = React.useState(() => Date.now());

  const [running, setRunning] = React.useState(false);
  const [canceling, setCanceling] = React.useState(false);
  const [rows, setRows] = React.useState<readonly ExportRow[]>([]);
  const [downloadPercent, setDownloadPercent] = React.useState<number | null>(null);

  const [previewDoc, setPreviewDoc] = React.useState<{ title: string; content: string } | null>(null);
  const [previewLoadingPath, setPreviewLoadingPath] = React.useState('');
  const [copyLoadingKey, setCopyLoadingKey] = React.useState('');
  const [copiedKeys, setCopiedKeys] = React.useState<ReadonlySet<string>>(() => new Set());
  const previewRef = React.useRef<HTMLDivElement>(null);
  const preparePreview = useDisclosureMotion(previewRef, Boolean(previewDoc));

  const jobIdRef = React.useRef('');
  const runningRef = React.useRef(false);
  const mountedRef = React.useRef(true);
  const resolvingSourcesRef = React.useRef<Set<string>>(new Set());
  const copyTimersRef = React.useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());
  const inlineInputRef = React.useRef<HTMLInputElement>(null);

  const canSilentDiagnose = Boolean(authStatus?.authorized && authStatus?.toolInstalled !== false);

  React.useEffect(() => {
    mountedRef.current = true;
    const timers = copyTimersRef.current;
    return () => {
      mountedRef.current = false;
      jobIdRef.current = '';
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
    };
  }, []);

  React.useEffect(() => {
    if (!visible || rows.length > 0 || recentExports.length === 0) return;
    setNowTick(Date.now());
    const timer = setInterval(() => {
      if (typeof document !== 'undefined' && document.visibilityState === 'hidden') return;
      setNowTick(Date.now());
    }, 60_000);
    return () => clearInterval(timer);
  }, [visible, rows.length, recentExports.length]);

  const flashCopied = React.useCallback((key: string) => {
    const timers = copyTimersRef.current;
    const prev = timers.get(key);
    if (prev) clearTimeout(prev);
    setCopiedKeys(cur => {
      const next = new Set(cur);
      next.add(key);
      return next;
    });
    const timer = setTimeout(() => {
      timers.delete(key);
      if (!mountedRef.current) return;
      setCopiedKeys(cur => {
        if (!cur.has(key)) return cur;
        const next = new Set(cur);
        next.delete(key);
        return next;
      });
    }, COPY_FLASH_MS);
    timers.set(key, timer);
  }, []);

  React.useEffect(() => {
    onRunningChange(running);
  }, [running, onRunningChange]);

  const resolveTitles = React.useCallback((sources: readonly string[]) => {
    if (!canSilentDiagnose) return;
    const toResolve = sources.filter(s => s && !resolvingSourcesRef.current.has(s));
    if (!toResolve.length) return;
    for (const s of toResolve) resolvingSourcesRef.current.add(s);

    setDraftItems(prev => prev.map(item => (
      toResolve.includes(item.source) && item.status === 'idle'
        ? { ...item, status: 'resolving' }
        : item
    )));

    void bridge.api.feishuExport('diagnose', { sources: toResolve, silent: true }).then(raw => {
      if (!mountedRef.current) return;
      const result = raw as { items?: readonly FeishuDiagnoseItem[]; needsAuth?: boolean; needsInstall?: boolean } | null;
      const items = Array.isArray(result?.items) ? result.items : [];
      if (!items.length) {
        setDraftItems(prev => prev.map(item => (
          toResolve.includes(item.source) && item.status === 'resolving'
            ? { ...item, status: 'idle' }
            : item
        )));
        return;
      }
      const bySource = new Map(items.map(it => [it.source, it]));
      setDraftItems(prev => prev.map(item => {
        const hit = bySource.get(item.source);
        if (!hit) {
          return toResolve.includes(item.source) && item.status === 'resolving'
            ? { ...item, status: 'idle' }
            : item;
        }
        if (hit.ok && hit.descriptor) {
          return {
            ...item,
            title: hit.descriptor.title || item.title,
            kind: hit.descriptor.kind || item.kind,
            status: 'ready',
            error: undefined,
          };
        }
        return {
          ...item,
          status: 'error',
          error: hit.error || '无法解析链接',
        };
      }));
    }).catch(() => {
      if (!mountedRef.current) return;
      setDraftItems(prev => prev.map(item => (
        toResolve.includes(item.source) && item.status === 'resolving'
          ? { ...item, status: 'idle' }
          : item
      )));
    }).finally(() => {
      for (const s of toResolve) resolvingSourcesRef.current.delete(s);
    });
  }, [bridge.api, canSilentDiagnose]);

  const appendParsedEntries = React.useCallback((entries: readonly ParsedEntry[]) => {
    if (!entries.length) return;
    const newlyAddedForResolve: string[] = [];
    setDraftItems(prev => {
      const existing = new Set(prev.map(item => item.source));
      const next = [...prev];
      for (const entry of entries) {
        if (existing.has(entry.source)) continue;
        existing.add(entry.source);
        const hasHint = Boolean(entry.hintedTitle);
        next.push({
          source: entry.source,
          title: entry.hintedTitle || shortFallbackLabel(entry.source),
          kind: inferKindFromSource(entry.source),
          status: hasHint ? 'ready' : 'idle',
        });
        if (!hasHint) newlyAddedForResolve.push(entry.source);
      }
      return next;
    });
    if (newlyAddedForResolve.length > 0 && canSilentDiagnose) {
      resolveTitles(newlyAddedForResolve);
    }
  }, [canSilentDiagnose, resolveTitles]);

  React.useEffect(() => {
    if (!canSilentDiagnose) return;
    const pending = draftItems.filter(item => item.status === 'idle').map(item => item.source);
    if (pending.length > 0) resolveTitles(pending);
  }, [canSilentDiagnose, draftItems, resolveTitles]);

  React.useEffect(() => {
    if (!initialLinks || !visible) return;
    if (!runningRef.current) {
      setRows(prev => (prev.length > 0 ? [] : prev));
      setPreviewDoc(null);
      setPreviewLoadingPath('');
    }
    appendParsedEntries(parseInputLinksWithHints(initialLinks, initialLinksHtml ?? ''));
    onConsumeInitialLinks?.();
  }, [initialLinks, initialLinksHtml, visible, appendParsedEntries, onConsumeInitialLinks]);

  const commitDraftText = React.useCallback((raw: string, html = ''): boolean => {
    const entries = parseInputLinksWithHints(raw, html);
    if (!entries.length) return false;
    appendParsedEntries(entries);
    setDraftText('');
    return true;
  }, [appendParsedEntries]);

  React.useEffect(() => {
    if (!bridge.api.onFeishuProgress) return undefined;
    return bridge.api.onFeishuProgress((event: FeishuExportProgress) => {
      if (!runningRef.current || event.jobId !== jobIdRef.current) return;
      const idx = Number(event.sourceIndex) || 0;
      if (event.phase === 'downloading') {
        if (typeof event.downloadPercent === 'number') {
          setDownloadPercent(event.downloadPercent);
        }
      } else {
        setDownloadPercent(null);
      }
      setRows(prev => prev.map((row, i) => {
        if (i !== idx) return row;
        return {
          ...row,
          title: event.rootTitle ? event.rootTitle : row.title,
          status: event.phase === 'error' ? 'error' : 'running',
          detail: event.message || row.detail,
          exportedDocs: typeof event.exportedDocs === 'number' ? event.exportedDocs : row.exportedDocs,
          imgIndex: typeof event.imgIndex === 'number' ? event.imgIndex : row.imgIndex,
          imgTotal: typeof event.imgTotal === 'number' ? event.imgTotal : row.imgTotal,
        };
      }));
    });
  }, [bridge.api]);

  const pendingEntries = React.useMemo(() => {
    const extra = draftText.trim() ? parseInputLinksWithHints(draftText) : [];
    if (!extra.length) return draftItems;
    const existing = new Set(draftItems.map(item => item.source));
    return [
      ...draftItems,
      ...extra
        .filter(e => !existing.has(e.source))
        .map<DraftSourceItem>(e => ({
          source: e.source,
          title: e.hintedTitle || shortFallbackLabel(e.source),
          kind: inferKindFromSource(e.source),
          status: e.hintedTitle ? 'ready' : 'idle',
        })),
    ];
  }, [draftItems, draftText]);

  const startExportItems = React.useCallback(async (itemsToExport: readonly DraftSourceItem[]) => {
    if (runningRef.current) return;
    if (!itemsToExport.length) {
      showToast('请先粘贴飞书文档链接', 'error');
      return;
    }
    let targetDir = config.outputDir.trim();
    if (!targetDir) {
      const chosen = await bridge.api.feishuExport('chooseOutputDir', { currentDir: '' }).catch(() => null) as string | null;
      if (!mountedRef.current) return;
      if (!chosen) return;
      targetDir = chosen;
      await onPatchConfig({ outputDir: chosen });
    }

    const vlmEnabled = Boolean(providerId && modelId.trim());
    const effectiveVlmMode = vlmEnabled ? vlmScope : 'none';
    const sources = itemsToExport.map(item => item.source);

    const jobId = `feishu-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
    jobIdRef.current = jobId;
    runningRef.current = true;
    setRunning(true);
    setCanceling(false);
    setDownloadPercent(null);
    setPreviewDoc(null);
    setPreviewLoadingPath('');
    setRows(itemsToExport.map((item, idx) => ({
      source: item.source,
      title: item.status === 'ready' ? item.title : item.source,
      kind: item.kind || inferKindFromSource(item.source),
      status: idx === 0 ? 'running' : 'waiting',
      detail: idx === 0 ? (authStatus?.toolInstalled === false ? '正在准备导出组件' : '连接飞书中') : '等待中',
      exportedDocs: 0,
      imgIndex: 0,
      imgTotal: 0,
      outputPath: '',
      outputDir: targetDir,
      result: null,
    })));

    try {
      const batch = await bridge.api.feishuExport('startExport', {
        jobId,
        sources,
        outputDir: targetDir,
        maxDepth: config.maxDepth,
        includeWikiChildren: config.includeWikiChildren,
        compactSheet: true,
        compactWhiteboard: true,
        vlmMode: effectiveVlmMode,
        providerId,
        modelId,
      }) as FeishuExportBatchResult;

      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      const results = Array.isArray(batch?.results) ? batch.results : [];
      const exportedAt = Date.now();
      const succeededRecents: FeishuRecentExport[] = [];
      for (const matched of results) {
        if (!matched?.ok || !matched.outputPath) continue;
        const itemHint = itemsToExport.find(it => it.source === matched.source);
        succeededRecents.push({
          source: matched.source,
          title: matched.title || itemHint?.title || shortFallbackLabel(matched.source),
          kind: matched.kind || itemHint?.kind || inferKindFromSource(matched.source),
          outputPath: matched.outputPath,
          exportedAt,
        });
      }
      if (succeededRecents.length > 0) {
        setNowTick(exportedAt);
        setRecentExports(prev => {
          const next = mergeRecentExports(prev, succeededRecents);
          saveRecentExports(next);
          return next;
        });
      }
      setRows(prev => prev.map(row => {
        const matched = results.find(r => r.source === row.source);
        if (!matched) {
          return {
            ...row,
            status: 'error',
            detail: batch?.canceled ? '已取消' : '未完成',
          };
        }
        const hasWarn = matched.ok && (
          matched.summary.permissionWarnings.length > 0
          || matched.summary.weakFallbackDocs.length > 0
          || matched.summary.vlm.imagesFailed > 0
          || matched.summary.compaction.errors.length > 0
        );
        return {
          ...row,
          title: matched.title || row.title,
          kind: matched.kind || row.kind,
          status: matched.ok ? (hasWarn ? 'warn' : 'ok') : 'error',
          detail: formatSummaryDetail(matched),
          outputPath: matched.outputPath || '',
          outputDir: matched.outputDir || row.outputDir,
          result: matched,
        };
      }));
      void bridge.api.feishuExport('getAuthStatus')
        .then(s => { if (mountedRef.current && s) onAuthStatusChange(s as FeishuAuthStatus); })
        .catch(() => undefined);
    } catch (error) {
      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      const msg = cleanError(error, '飞书导出失败');
      setRows(prev => prev.map(row => (row.status === 'ok' || row.status === 'warn')
        ? row
        : { ...row, status: 'error', detail: msg }));
      showToast(msg, 'error');
    } finally {
      if (mountedRef.current && jobIdRef.current === jobId) {
        jobIdRef.current = '';
        runningRef.current = false;
        setRunning(false);
        setCanceling(false);
        setDownloadPercent(null);
      }
    }
  }, [config, providerId, modelId, vlmScope, authStatus?.toolInstalled, bridge.api, onPatchConfig, onAuthStatusChange]);

  const handleStartExport = React.useCallback(async () => {
    if (runningRef.current) return;
    if (draftText.trim()) {
      commitDraftText(draftText);
    }
    await startExportItems(pendingEntries);
  }, [pendingEntries, draftText, commitDraftText, startExportItems]);

  const handleReexportRecent = React.useCallback((item: FeishuRecentExport) => {
    if (runningRef.current) return;
    void startExportItems([{
      source: item.source,
      title: item.title,
      kind: item.kind,
      status: 'ready',
    }]);
  }, [startExportItems]);

  const handleRemoveRecent = React.useCallback((source: string) => {
    setRecentExports(prev => {
      const next = prev.filter(item => item.source !== source);
      saveRecentExports(next);
      return next;
    });
  }, []);

  const handleCancelExport = React.useCallback(() => {
    const jobId = jobIdRef.current;
    if (!jobId || canceling) return;
    setCanceling(true);
    void bridge.api.feishuExport('cancelExport', { jobId }).catch(error => {
      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      setCanceling(false);
      showToast(cleanError(error, '取消失败'), 'error');
    });
  }, [canceling, bridge.api]);

  const handleReset = React.useCallback(() => {
    if (runningRef.current) return;
    setRows([]);
    setDownloadPercent(null);
    setPreviewDoc(null);
    setPreviewLoadingPath('');
  }, []);

  const handleClearDrafts = React.useCallback(() => {
    if (runningRef.current) return;
    setDraftItems([]);
    setDraftText('');
  }, []);

  const handleRemoveDraft = React.useCallback((source: string) => {
    setDraftItems(prev => prev.filter(item => item.source !== source));
  }, []);

  const handlePreview = React.useCallback(async (row: ExportRow) => {
    if (!row.outputPath) return;
    setPreviewLoadingPath(row.outputPath);
    try {
      const content = await bridge.api.feishuExport('readOutput', { outputPath: row.outputPath }) as string;
      if (!mountedRef.current) return;
      preparePreview();
      setPreviewDoc({ title: row.title, content: content || '文件为空' });
    } catch (error) {
      if (mountedRef.current) showToast(cleanError(error, '无法读取 Markdown'), 'error');
    } finally {
      if (mountedRef.current) setPreviewLoadingPath('');
    }
  }, [bridge.api, preparePreview]);

  const handleOpen = React.useCallback(async (outputPath: string) => {
    try {
      await bridge.api.feishuExport('openOutput', { outputPath });
    } catch (error) {
      showToast(cleanError(error, '无法打开输出位置'), 'error');
    }
  }, [bridge.api]);

  const handleCopyContent = React.useCallback(async (outputPath: string, key: string) => {
    if (!outputPath || copyLoadingKey === key) return;
    setCopyLoadingKey(key);
    try {
      const content = await bridge.api.feishuExport('readOutput', { outputPath }) as string;
      if (!mountedRef.current) return;
      if (typeof content !== 'string' || !content) {
        showToast('Markdown 文件为空', 'info');
        return;
      }
      const res = await copyTextToClipboard(bridge.api.copyText, content);
      if (!mountedRef.current) return;
      if (res.ok) {
        flashCopied(key);
        showToast('已复制 Markdown 正文', 'success', 'feishu-copy-feedback');
      } else {
        showToast(cleanError(res.error, '复制正文失败'), 'error');
      }
    } catch (error) {
      if (mountedRef.current) showToast(cleanError(error, '无法读取 Markdown'), 'error');
    } finally {
      if (mountedRef.current) setCopyLoadingKey(cur => (cur === key ? '' : cur));
    }
  }, [bridge.api, copyLoadingKey, flashCopied]);

  const handleCopyPath = React.useCallback(async (outputPath: string, key: string) => {
    if (!outputPath) return;
    const res = await copyTextToClipboard(bridge.api.copyText, outputPath);
    if (!mountedRef.current) return;
    if (res.ok) {
      flashCopied(key);
      showToast('已复制输出路径', 'success', 'feishu-copy-feedback');
    } else {
      showToast(cleanError(res.error, '复制路径失败'), 'error');
    }
  }, [bridge.api.copyText, flashCopied]);

  const handleCopyAllPaths = React.useCallback(async () => {
    const paths = rows
      .filter(r => (r.status === 'ok' || r.status === 'warn') && Boolean(r.outputPath))
      .map(r => r.outputPath);
    if (paths.length < 2) return;
    const res = await copyTextToClipboard(bridge.api.copyText, paths.join('\n'));
    if (!mountedRef.current) return;
    if (res.ok) {
      flashCopied('all-paths');
      showToast(`已复制 ${paths.length} 个输出路径`, 'success', 'feishu-copy-feedback');
    } else {
      showToast(cleanError(res.error, '复制路径失败'), 'error');
    }
  }, [bridge.api.copyText, flashCopied, rows]);

  const handleCopyPreview = React.useCallback(async () => {
    if (!previewDoc?.content) return;
    const res = await copyTextToClipboard(bridge.api.copyText, previewDoc.content);
    if (!mountedRef.current) return;
    if (res.ok) {
      flashCopied('preview-md');
      showToast('已复制 Markdown 正文', 'success', 'feishu-copy-feedback');
    } else {
      showToast(cleanError(res.error, '复制正文失败'), 'error');
    }
  }, [bridge.api.copyText, flashCopied, previewDoc?.content]);

  const handlePasteIntoDraft = React.useCallback((e: React.ClipboardEvent<HTMLTextAreaElement | HTMLInputElement>) => {
    const plain = e.clipboardData?.getData('text/plain') || '';
    const html = e.clipboardData?.getData('text/html') || '';
    const entries = parseInputLinksWithHints(plain, html);
    const shouldExtract = entries.length > 1 || entries.some(entry => isFeishuSourceText(entry.source));
    if (!shouldExtract) return;
    e.preventDefault();
    const combined = draftText.trim() ? `${draftText.trim()}\n${plain}` : plain;
    commitDraftText(combined, html);
  }, [draftText, commitDraftText]);

  const handleDraftChange = React.useCallback((nextValue: string) => {
    if (SPLIT_SEPARATORS_RE.test(nextValue)) {
      const lastChar = nextValue[nextValue.length - 1] || '';
      if (/[\r\n\s\u3000,，、;；]/u.test(lastChar) && isFeishuSourceText(nextValue)) {
        commitDraftText(nextValue);
        return;
      }
    }
    setDraftText(nextValue);
  }, [commitDraftText]);

  const handleInputKeyDown = React.useCallback((e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      if (draftText.trim()) {
        commitDraftText(draftText);
      } else if ((e.ctrlKey || e.metaKey) && pendingEntries.length > 0 && !running) {
        void handleStartExport();
      }
    } else if (e.key === 'Backspace' && !draftText && draftItems.length > 0) {
      setDraftItems(prev => prev.slice(0, -1));
    }
  }, [draftText, draftItems.length, pendingEntries.length, running, commitDraftText, handleStartExport]);

  const finishedCount = rows.filter(r => r.status === 'ok' || r.status === 'warn' || r.status === 'error').length;
  const failedCount = rows.filter(r => r.status === 'error').length;
  const totalExportedDocs = rows.reduce((sum, r) => sum + r.exportedDocs, 0);
  const activeVlmRow = rows.find(r => r.status === 'running' && r.imgTotal > 0);
  const progressTitle = running
    ? (canceling ? '正在取消' : '导出中')
    : failedCount > 0
      ? `${failedCount} 个失败`
      : '已完成';

  let headerMeta = '';
  if (running) {
    if (downloadPercent !== null) {
      headerMeta = downloadPercent >= 100 ? '校验组件' : `下载组件 ${downloadPercent}%`;
    } else if (rows.length > 1) {
      headerMeta = `${finishedCount} / ${rows.length}`;
    } else if (activeVlmRow) {
      headerMeta = `识图 ${activeVlmRow.imgIndex} / ${activeVlmRow.imgTotal}`;
    } else if (totalExportedDocs > 0) {
      headerMeta = `已导出 ${totalExportedDocs} 篇`;
    }
  } else if (rows.length > 1) {
    headerMeta = `${finishedCount} / ${rows.length}`;
  }

  const completedPathsCount = rows.filter(r => (r.status === 'ok' || r.status === 'warn') && Boolean(r.outputPath)).length;
  const allWarnings = rows.flatMap(r => r.result?.summary.permissionWarnings ?? []);
  const allWeakDocs = rows.flatMap(r => r.result?.summary.weakFallbackDocs ?? []);
  const allVlmFailures = rows.flatMap(r => r.result?.summary.vlm.failures ?? []);

  const submitLabel = pendingEntries.length > 1 ? `导出 ${pendingEntries.length} 篇` : '开始导出';

  return (
    <div id="feishuPanel" hidden={!visible}>
      {authStatus?.error && (
        <InlineErrorNotice
          className="feishu-inline-error"
          message={authStatus.error}
          source="feishu-export:auth"
          errorCode="feishu_auth_failed"
        />
      )}

      {rows.length === 0 && (
        <>
          <div className="feishu-sheet">
            <div
              className="feishu-well"
              data-has-items={draftItems.length > 0 ? 'true' : 'false'}
              onClick={e => {
                if (draftItems.length === 0 || (e.target as HTMLElement).closest('button, input')) return;
                inlineInputRef.current?.focus();
              }}
            >
              {draftItems.length === 0 ? (
                <textarea
                  id="feishuLinksInput"
                  className="feishu-textarea"
                  rows={4}
                  value={draftText}
                  disabled={running}
                  aria-label="飞书文档链接"
                  placeholder={EMPTY_PLACEHOLDER}
                  onPaste={handlePasteIntoDraft}
                  onChange={e => handleDraftChange(e.target.value)}
                  onBlur={() => {
                    if (draftText.trim() && isFeishuSourceText(draftText)) {
                      commitDraftText(draftText);
                    }
                  }}
                  onKeyDown={e => {
                    if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && pendingEntries.length > 0 && !running) {
                      e.preventDefault();
                      void handleStartExport();
                    }
                  }}
                />
              ) : (
                <>
                  <ul className="feishu-items" aria-label="待导出飞书文档">
                    {draftItems.map(item => (
                      <li key={item.source} className="feishu-item" data-status={item.status} title={item.source}>
                        <span className="feishu-item-icon" aria-hidden="true">
                          {item.kind === 'sheet' || item.kind === 'bitable' ? <Table2 /> : <FileText />}
                        </span>
                        <span className="feishu-item-title">{item.title}</span>
                        {item.status === 'resolving' && <span className="feishu-item-note">识别标题…</span>}
                        {item.status === 'error' && item.error && <span className="feishu-item-note" data-error="true">{item.error}</span>}
                        <button
                          type="button"
                          className="feishu-item-remove"
                          aria-label={`移除 ${item.title}`}
                          disabled={running}
                          onClick={() => handleRemoveDraft(item.source)}
                        >
                          <X />
                        </button>
                      </li>
                    ))}
                  </ul>
                  <input
                    ref={inlineInputRef}
                    id="feishuLinksInput"
                    type="text"
                    className="feishu-add-input"
                    value={draftText}
                    disabled={running}
                    aria-label="继续添加飞书文档链接"
                    placeholder={CONTINUE_PLACEHOLDER}
                    onPaste={handlePasteIntoDraft}
                    onChange={e => handleDraftChange(e.target.value)}
                    onBlur={() => {
                      if (draftText.trim() && isFeishuSourceText(draftText)) {
                        commitDraftText(draftText);
                      }
                    }}
                    onKeyDown={handleInputKeyDown}
                  />
                </>
              )}
            </div>

            <div className="feishu-footer">
              {draftItems.length > 0 && (
                <Button variant="danger-ghost" size="sm" type="button" disabled={running} onClick={handleClearDrafts}>
                  清空
                </Button>
              )}
              <button
                type="button"
                id="feishuStartBtn"
                className="tp-primary"
                disabled={running || pendingEntries.length === 0}
                onClick={() => void handleStartExport()}
              >
                {submitLabel}
              </button>
            </div>
          </div>

          {!running && recentExports.length > 0 && (
            <section className="feishu-recent-section" aria-label="最近导出">
              <div className="feishu-recent-head">
                <h2>最近导出</h2>
              </div>
              <ul className="feishu-recent-list">
                {recentExports.map(item => {
                  const copyKey = `recent-md:${item.source}`;
                  const isCopied = copiedKeys.has(copyKey);
                  const isCopying = copyLoadingKey === copyKey;
                  const pinnedActions = isCopied || isCopying;
                  return (
                    <li
                      key={item.source}
                      className="feishu-recent-row"
                      data-pinned-actions={pinnedActions ? 'true' : undefined}
                    >
                      <span className="feishu-recent-ic" aria-hidden="true">
                        {item.kind === 'sheet' || item.kind === 'bitable' ? <Table2 /> : <FileText />}
                      </span>
                      <span className="feishu-recent-title" title={item.title}>
                        {item.title}
                      </span>
                      <div className="feishu-recent-end">
                        <span className="feishu-recent-time">{formatRelativeTime(item.exportedAt, nowTick)}</span>
                        <div className="feishu-recent-actions">
                          <Button
                            variant="ghost"
                            size="sm"
                            type="button"
                            onClick={() => handleReexportRecent(item)}
                          >
                            重新导出
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            type="button"
                            reserveLabel="复制正文"
                            data-copied={isCopied ? 'true' : undefined}
                            disabled={isCopying}
                            onClick={() => void handleCopyContent(item.outputPath, copyKey)}
                          >
                            {isCopying ? '读取中…' : isCopied ? '已复制' : '复制正文'}
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            type="button"
                            onClick={() => void handleOpen(item.outputPath)}
                          >
                            打开
                          </Button>
                          <button
                            type="button"
                            className="feishu-recent-remove"
                            aria-label={`移除 ${item.title}`}
                            onClick={() => handleRemoveRecent(item.source)}
                          >
                            <X aria-hidden="true" />
                          </button>
                        </div>
                      </div>
                    </li>
                  );
                })}
              </ul>
            </section>
          )}
        </>
      )}

      <div className="excel-work" id="feishuWork" data-open={rows.length > 0 ? 'true' : 'false'}>
        <div className="feishu-work-head">
          <div className="feishu-work-status">
            {running && <LoaderCircle className="sync-button-spinner" aria-hidden="true" />}
            <strong>{progressTitle}</strong>
            {headerMeta && <span className="feishu-work-meta">{headerMeta}</span>}
          </div>
          {running && (
            <Button variant="danger-ghost" size="sm" type="button" disabled={canceling} onClick={handleCancelExport}>
              {canceling ? '取消中…' : '取消'}
            </Button>
          )}
          {!running && (
            <div className="feishu-work-head-actions">
              {completedPathsCount >= 2 && (
                <Button
                  variant="ghost"
                  size="sm"
                  type="button"
                  reserveLabel="复制全部路径"
                  data-copied={copiedKeys.has('all-paths') ? 'true' : undefined}
                  onClick={() => void handleCopyAllPaths()}
                >
                  {copiedKeys.has('all-paths') ? '已复制' : '复制全部路径'}
                </Button>
              )}
              <Button variant="ghost" size="sm" type="button" onClick={handleReset}>
                再导一批
              </Button>
            </div>
          )}
        </div>

        <div>
          {rows.map((row, idx) => {
            const mdKey = `row-md:${idx}:${row.outputPath}`;
            const pathKey = `row-path:${idx}:${row.outputPath}`;
            const isMdCopied = copiedKeys.has(mdKey);
            const isMdCopying = copyLoadingKey === mdKey;
            const isPathCopied = copiedKeys.has(pathKey);
            return (
              <div key={idx} className="excel-file" data-status={row.status}>
                <div className="excel-file-main">
                  <span className="excel-file-name" title={row.source}>{row.title}</span>
                  <span className="excel-file-detail">{row.detail}</span>
                </div>
                {row.outputPath && (
                  <div className="excel-file-actions">
                    <Button
                      variant="ghost"
                      size="sm"
                      type="button"
                      reserveLabel="读取中…"
                      disabled={previewLoadingPath === row.outputPath}
                      onClick={() => void handlePreview(row)}
                    >
                      {previewLoadingPath === row.outputPath ? '读取中…' : '预览'}
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      type="button"
                      reserveLabel="复制正文"
                      data-copied={isMdCopied ? 'true' : undefined}
                      disabled={isMdCopying}
                      onClick={() => void handleCopyContent(row.outputPath, mdKey)}
                    >
                      {isMdCopying ? '读取中…' : isMdCopied ? '已复制' : '复制正文'}
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      type="button"
                      reserveLabel="复制路径"
                      data-copied={isPathCopied ? 'true' : undefined}
                      onClick={() => void handleCopyPath(row.outputPath, pathKey)}
                    >
                      {isPathCopied ? '已复制' : '复制路径'}
                    </Button>
                    <Button variant="ghost" size="sm" type="button" onClick={() => void handleOpen(row.outputPath)}>
                      打开
                    </Button>
                  </div>
                )}
              </div>
            );
          })}
        </div>

        {(allWarnings.length > 0 || allWeakDocs.length > 0 || allVlmFailures.length > 0) && !running && (
          <details className="feishu-warnings">
            <summary>
              导出提醒（{allWarnings.length + allWeakDocs.length + allVlmFailures.length} 项）
            </summary>
            <ul>
              {allWeakDocs.map((title, idx) => (
                <li key={`w-${idx}`}>《{title}》已使用单元格直读导出。</li>
              ))}
              {allWarnings.map((item, idx) => (
                <li key={`p-${idx}`}>
                  {item.label}：{item.reason}
                </li>
              ))}
              {allVlmFailures.map((err, idx) => (
                <li key={`v-${idx}`}>识图未完成：{err}</li>
              ))}
            </ul>
          </details>
        )}

        <div ref={previewRef} className="excel-preview" data-open={previewDoc ? 'true' : 'false'}>
          <div className="preview-head">
            <h2>{previewDoc ? previewDoc.title : 'Markdown 预览'}</h2>
            <div className="preview-head-actions">
              {previewDoc && (
                <Button
                  variant="ghost"
                  size="sm"
                  type="button"
                  reserveLabel="复制正文"
                  data-copied={copiedKeys.has('preview-md') ? 'true' : undefined}
                  onClick={() => void handleCopyPreview()}
                >
                  {copiedKeys.has('preview-md') ? '已复制' : '复制正文'}
                </Button>
              )}
              <Button
                variant="ghost"
                size="sm"
                type="button"
                onClick={() => { preparePreview(); setPreviewLoadingPath(''); setPreviewDoc(null); }}
              >
                关闭
              </Button>
            </div>
          </div>
          <pre>{previewDoc?.content ?? ''}</pre>
        </div>
      </div>
    </div>
  );
}
