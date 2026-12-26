import * as React from 'react';
import { Dialog } from '@base-ui/react/dialog';
import {
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  FileCode2,
  FolderOpen,
  LoaderCircle,
  Plus,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { DialogCloseButton } from '@/components/ui/dialog-close-button';
import { HoverTip } from '@/components/ui/help-label';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import { RefreshButton } from '@/components/ui/refresh-button';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { ProviderIcon, type ProviderIconKind } from '@/features/settings/ProviderIcon';

export type ClientDistributionState = 'linked' | 'other' | 'none' | 'broken';

export interface ClientDistributionItem {
  readonly id: string;
  readonly label: string;
  readonly icon: string;
  /** 客户端管理中已关联的客户端。 */
  readonly managed?: boolean;
  /** 本机已检测到该客户端安装或配置目录。 */
  readonly found: boolean;
  /** 磁盘上的当前接入/安装状态。 */
  readonly state: ClientDistributionState;
  /** 异常或跨设备状态说明。 */
  readonly note?: string;
  /** 写入完成后的生效提示。 */
  readonly hint?: string;
  /** 目标配置文件路径（仅用于悬停提示，不在行内铺陈）。 */
  readonly settings?: string;
  /** 用户手动添加的自定义配置文件。 */
  readonly custom?: boolean;
}

export interface ClientDistributionChange {
  readonly item: ClientDistributionItem;
  readonly checked: boolean;
}

export interface ClientDistributionApplyResult {
  readonly id: string;
  readonly ok: boolean;
  readonly hint?: string;
  readonly error?: string;
}

export interface ClientDistributionScope {
  readonly value: 'global' | 'project';
  readonly onChange: (value: 'global' | 'project') => void;
  readonly projectDir?: string;
  readonly onPickProjectDir?: () => void;
}

export interface ClientDistributionManualConfig {
  readonly pathLabel?: string;
  readonly pathPlaceholder?: string;
  readonly snippetLabel?: string;
  readonly snippet?: string;
  readonly onBrowseFile?: () => Promise<string | null | undefined>;
  readonly onAddCustomFile?: (path: string) => Promise<{ id?: string; hint?: string } | void>;
  readonly onCopySnippet?: (text: string) => Promise<void> | void;
}

export interface ClientDistributionEmptyAction {
  readonly label: string;
  readonly onClick: (trigger: HTMLButtonElement) => void;
}

export interface ClientDistributionDialogProps {
  readonly open: boolean;
  readonly title: string;
  readonly subject?: string;
  readonly ariaLabel?: string;
  readonly finalFocus?: React.RefObject<HTMLElement | null>;
  readonly onClose: () => void;
  readonly items: readonly ClientDistributionItem[] | null;
  readonly loadingLabel?: string;
  readonly error?: string;
  readonly errorSource?: string;
  readonly errorCode?: string;
  readonly rescanning?: boolean;
  readonly onRescan?: () => Promise<void> | void;
  readonly scope?: ClientDistributionScope;
  readonly manualConfig?: ClientDistributionManualConfig;
  readonly emptyFallbackAction?: ClientDistributionEmptyAction;
  readonly primaryActionLabel?: string;
  readonly applyingLabel?: string;
  readonly cancelLabel?: string;
  readonly discoverLabel?: string;
  readonly onApplyChanges: (
    changes: readonly ClientDistributionChange[],
  ) => Promise<readonly ClientDistributionApplyResult[]>;
}

type DialogView = 'main' | 'discover' | 'manual';

interface FailureState {
  readonly error: string;
  readonly targetChecked: boolean;
}

interface RowNote {
  readonly text: string;
  readonly tone: 'quiet' | 'warn' | 'danger';
  readonly failed?: boolean;
}

const SCOPE_OPTIONS = [
  { value: 'global', label: '全局' },
  { value: 'project', label: '项目' },
] as const;

/** 可复用的客户端分发弹窗：支持真机调试、安装 MCP、安装 Skill 等统一的多客户端批量配置流。 */
export function ClientDistributionDialog(props: ClientDistributionDialogProps): React.ReactElement {
  const {
    open,
    title,
    subject,
    ariaLabel,
    finalFocus,
    onClose,
    items,
    loadingLabel = '正在检查本机客户端',
    error,
    errorSource = 'client-distribution',
    errorCode = 'client_distribution_failed',
    rescanning = false,
    onRescan,
    scope,
    manualConfig,
    emptyFallbackAction,
    primaryActionLabel = '应用',
    applyingLabel = '应用中',
    cancelLabel = '取消',
    discoverLabel = '其他客户端',
    onApplyChanges,
  } = props;

  const [view, setView] = React.useState<DialogView>('main');
  const [manualBackView, setManualBackView] = React.useState<'main' | 'discover'>('discover');
  const [showMissing, setShowMissing] = React.useState(false);
  const [draft, setDraft] = React.useState<Record<string, boolean>>({});
  const [pinnedIds, setPinnedIds] = React.useState<ReadonlySet<string>>(() => new Set());
  const [failedMap, setFailedMap] = React.useState<Record<string, FailureState>>({});
  const [feedbackMap, setFeedbackMap] = React.useState<Record<string, string>>({});
  const [applying, setApplying] = React.useState(false);
  const [busyIds, setBusyIds] = React.useState<ReadonlySet<string>>(() => new Set());
  const [localRescanning, setLocalRescanning] = React.useState(false);

  const [manualPath, setManualPath] = React.useState('');
  const [manualAdding, setManualAdding] = React.useState(false);
  const [manualError, setManualError] = React.useState('');
  const [copied, setCopied] = React.useState(false);

  const mountedRef = React.useRef(true);
  const copyTimerRef = React.useRef<number | null>(null);
  const wasOpenRef = React.useRef(false);

  React.useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    };
  }, []);

  React.useEffect(() => {
    if (open && !wasOpenRef.current) {
      setView('main');
      setManualBackView('discover');
      setShowMissing(false);
      setDraft({});
      setPinnedIds(new Set());
      setFailedMap({});
      setFeedbackMap({});
      setApplying(false);
      setBusyIds(new Set());
      setManualPath('');
      setManualAdding(false);
      setManualError('');
      setCopied(false);
    }
    wasOpenRef.current = open;
  }, [open]);

  const list = items ?? [];

  const { mainItems, discoverFound, discoverMissing } = React.useMemo(() => {
    const core = list.filter(
      (item) =>
        item.state !== 'none' ||
        item.custom === true ||
        (item.managed === true && item.found) ||
        pinnedIds.has(item.id),
    );
    const primarySource = core.length > 0 ? core : list.filter((item) => item.found);
    const sortedMain = primarySource
      .slice()
      .sort((a, b) => Number(!a.managed) - Number(!b.managed));
    const mainIdSet = new Set(sortedMain.map((item) => item.id));
    const rest = list.filter((item) => !mainIdSet.has(item.id));
    return {
      mainItems: sortedMain,
      discoverFound: rest.filter((item) => item.found),
      discoverMissing: rest.filter((item) => !item.found),
    };
  }, [list, pinnedIds]);

  const pendingChanges = React.useMemo<ClientDistributionChange[]>(() => {
    const changes: ClientDistributionChange[] = [];
    for (const item of list) {
      const next = draft[item.id];
      if (next !== undefined && next !== (item.state === 'linked')) {
        changes.push({ item, checked: next });
      }
    }
    return changes;
  }, [list, draft]);

  const retryableFailures = React.useMemo<ClientDistributionChange[]>(() => {
    const out: ClientDistributionChange[] = [];
    for (const item of list) {
      const fail = failedMap[item.id];
      if (fail && draft[item.id] === undefined) {
        out.push({ item, checked: fail.targetChecked });
      }
    }
    return out;
  }, [list, failedMap, draft]);

  const hasDiscoverContent = discoverFound.length > 0 || discoverMissing.length > 0;
  const hasManualCapability = Boolean(
    manualConfig && (manualConfig.onAddCustomFile || manualConfig.snippet),
  );
  const rescanBusy = rescanning || localRescanning;

  const promoteSelectedDrafts = React.useCallback(() => {
    setPinnedIds((prev) => {
      const next = new Set(prev);
      let changed = false;
      for (const [id, checked] of Object.entries(draft)) {
        if (checked && !next.has(id)) {
          next.add(id);
          changed = true;
        }
      }
      return changed ? next : prev;
    });
  }, [draft]);

  const goBack = React.useCallback(() => {
    if (view === 'manual') {
      setManualError('');
      setView(manualBackView);
      return;
    }
    if (view === 'discover') {
      promoteSelectedDrafts();
      setView('main');
    }
  }, [view, manualBackView, promoteSelectedDrafts]);

  const toggleItem = React.useCallback((item: ClientDistributionItem) => {
    if (applying || item.state === 'broken') return;
    const baseChecked = item.state === 'linked';
    setDraft((prev) => {
      const current = prev[item.id] ?? baseChecked;
      const nextVal = !current;
      const copy = { ...prev };
      if (nextVal === baseChecked) {
        delete copy[item.id];
      } else {
        copy[item.id] = nextVal;
      }
      return copy;
    });
    setFailedMap((prev) => {
      if (!prev[item.id]) return prev;
      const copy = { ...prev };
      delete copy[item.id];
      return copy;
    });
    setFeedbackMap((prev) => {
      if (!prev[item.id]) return prev;
      const copy = { ...prev };
      delete copy[item.id];
      return copy;
    });
  }, [applying]);

  const handleApply = React.useCallback(async (retryOnly: boolean) => {
    const batch = retryOnly
      ? retryableFailures
      : [...pendingChanges, ...retryableFailures];
    if (batch.length === 0 || applying) return;
    const targetById = new Map(batch.map((c) => [c.item.id, c.checked]));
    setApplying(true);
    setBusyIds(new Set(batch.map((c) => c.item.id)));
    setFailedMap((prev) => {
      const copy = { ...prev };
      for (const c of batch) delete copy[c.item.id];
      return copy;
    });
    try {
      const results = await onApplyChanges(batch);
      if (!mountedRef.current) return;
      const resultById = new Map(results.map((r) => [r.id, r]));
      setDraft((prev) => {
        const copy = { ...prev };
        for (const c of batch) delete copy[c.item.id];
        return copy;
      });
      setFailedMap((prev) => {
        const copy = { ...prev };
        for (const c of batch) {
          const res = resultById.get(c.item.id);
          if (!res || !res.ok) {
            copy[c.item.id] = {
              error: res?.error || '操作未能完成，请重试',
              targetChecked: c.checked,
            };
          } else {
            delete copy[c.item.id];
          }
        }
        return copy;
      });
      setFeedbackMap((prev) => {
        const copy = { ...prev };
        for (const c of batch) {
          const res = resultById.get(c.item.id);
          if (res?.ok) {
            copy[c.item.id] = res.hint || (c.checked ? (c.item.hint || '已应用') : '已移除');
          } else {
            delete copy[c.item.id];
          }
        }
        return copy;
      });
      setPinnedIds((prev) => {
        const next = new Set(prev);
        let changed = false;
        for (const c of batch) {
          const res = resultById.get(c.item.id);
          if (res?.ok && targetById.get(c.item.id)) {
            if (!next.has(c.item.id)) {
              next.add(c.item.id);
              changed = true;
            }
          }
        }
        return changed ? next : prev;
      });
    } catch (e) {
      if (!mountedRef.current) return;
      const reason = e instanceof Error ? e.message : String(e);
      setDraft((prev) => {
        const copy = { ...prev };
        for (const c of batch) delete copy[c.item.id];
        return copy;
      });
      setFailedMap((prev) => {
        const copy = { ...prev };
        for (const c of batch) {
          copy[c.item.id] = { error: reason, targetChecked: c.checked };
        }
        return copy;
      });
    } finally {
      if (mountedRef.current) {
        setApplying(false);
        setBusyIds(new Set());
      }
    }
  }, [applying, onApplyChanges, pendingChanges, retryableFailures]);

  const handleRescan = React.useCallback(async () => {
    if (!onRescan || rescanBusy) return;
    setLocalRescanning(true);
    try {
      await onRescan();
    } finally {
      if (mountedRef.current) setLocalRescanning(false);
    }
  }, [onRescan, rescanBusy]);

  const handleBrowseFile = React.useCallback(async () => {
    if (!manualConfig?.onBrowseFile || manualAdding) return;
    setManualError('');
    try {
      const picked = await manualConfig.onBrowseFile();
      if (mountedRef.current && picked) {
        setManualPath(picked);
      }
    } catch (e) {
      if (mountedRef.current) {
        setManualError(e instanceof Error ? e.message : String(e));
      }
    }
  }, [manualConfig, manualAdding]);

  const handleAddCustomFile = React.useCallback(async (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = manualPath.trim();
    if (!trimmed || !manualConfig?.onAddCustomFile || manualAdding) return;
    setManualAdding(true);
    setManualError('');
    try {
      const res = await manualConfig.onAddCustomFile(trimmed);
      if (!mountedRef.current) return;
      if (res?.id) {
        setPinnedIds((prev) => {
          const next = new Set(prev);
          next.add(res.id!);
          return next;
        });
        if (res.hint) {
          setFeedbackMap((prev) => ({ ...prev, [res.id!]: res.hint! }));
        }
      }
      setManualPath('');
      setView('main');
    } catch (e) {
      if (mountedRef.current) {
        setManualError(e instanceof Error ? e.message : String(e));
      }
    } finally {
      if (mountedRef.current) setManualAdding(false);
    }
  }, [manualPath, manualConfig, manualAdding]);

  const handleCopySnippet = React.useCallback(async () => {
    if (!manualConfig?.snippet) return;
    try {
      if (manualConfig.onCopySnippet) {
        await manualConfig.onCopySnippet(manualConfig.snippet);
      } else {
        await navigator.clipboard?.writeText(manualConfig.snippet);
      }
      if (!mountedRef.current) return;
      setCopied(true);
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => {
        if (mountedRef.current) setCopied(false);
      }, 1600);
    } catch (e) {
      if (mountedRef.current) {
        setManualError(e instanceof Error ? e.message : String(e));
      }
    }
  }, [manualConfig]);

  const noteFor = (item: ClientDistributionItem, checked: boolean, isPending: boolean): RowNote | null => {
    const failure = failedMap[item.id];
    if (failure) return { text: failure.error, tone: 'danger', failed: true };
    if (item.state === 'broken') {
      return { text: item.note || '配置文件无法解析', tone: 'danger', failed: true };
    }
    if (isPending && !checked) return { text: '将移除', tone: 'quiet' };
    if (isPending && checked && item.state === 'other') {
      return { text: '将切换到当前设备', tone: 'quiet' };
    }
    const feedback = feedbackMap[item.id];
    if (!isPending && feedback) return { text: feedback, tone: 'quiet' };
    if (!isPending && item.state === 'other' && item.note) {
      return { text: item.note, tone: 'warn' };
    }
    return null;
  };

  const renderClientRow = (item: ClientDistributionItem) => {
    const baseChecked = item.state === 'linked';
    const checked = draft[item.id] ?? baseChecked;
    const isPending = draft[item.id] !== undefined && draft[item.id] !== baseChecked;
    const isBusy = busyIds.has(item.id);
    const isBroken = item.state === 'broken';
    const note = noteFor(item, checked, isPending);
    const hasProblem = Boolean(note?.failed);

    return (
      <li
        key={item.id}
        className="cd-row"
        data-state={item.state}
        data-lit={checked ? 'true' : 'false'}
        data-problem={hasProblem ? 'true' : undefined}
      >
        <button
          type="button"
          role="switch"
          aria-checked={checked}
          aria-label={`接入 ${item.label}`}
          className="cd-row-btn"
          disabled={applying || isBroken}
          title={item.settings}
          onClick={() => toggleItem(item)}
        >
          <span className="cd-row-icon" aria-hidden="true">
            {item.icon === 'custom' ? (
              <FileCode2 size={16} strokeWidth={1.75} className="provider-brand-icon" />
            ) : (
              <ProviderIcon kind={item.icon as ProviderIconKind} />
            )}
          </span>
          <span className="cd-row-body">
            <b className="cd-row-name">{item.label}</b>
            {note && (
              <small
                className="cd-row-note"
                data-tone={note.tone}
                data-failed={note.failed ? 'true' : undefined}
              >
                {note.text}
              </small>
            )}
          </span>
          {isBusy && <LoaderCircle className="tp-spin cd-row-busy" aria-hidden="true" />}
          <span className="cd-micro-switch" aria-hidden="true" />
        </button>
      </li>
    );
  };

  const headingTitle = view === 'main' ? title : view === 'discover' ? discoverLabel : '手动配置';
  const retryMode = retryableFailures.length > 0 && pendingChanges.length === 0;
  const canApply = pendingChanges.length > 0 || retryableFailures.length > 0;

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="tp-sheet-layer" />
        <Dialog.Popup
          className="tp-sheet cd-dialog"
          aria-label={ariaLabel || title}
          finalFocus={finalFocus}
        >
          <header className="cd-head">
            <div className="cd-head-left">
              {view !== 'main' && (
                <HoverTip content="返回">
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="cd-back-btn"
                    aria-label="返回"
                    onClick={goBack}
                  >
                    <ChevronLeft size={16} strokeWidth={1.9} aria-hidden="true" />
                  </Button>
                </HoverTip>
              )}
              <div className="cd-title-group">
                <Dialog.Title className="cd-title">{headingTitle}</Dialog.Title>
                {subject && <p className="cd-subject">{subject}</p>}
              </div>
            </div>
            <div className="cd-head-right">
              {view === 'discover' && onRescan && (
                <RefreshButton
                  busy={rescanBusy}
                  label="重新检测"
                  title="重新检测本机客户端"
                  className="cd-head-action"
                  onClick={() => void handleRescan()}
                />
              )}
              <DialogCloseButton className="tp-sheet-close cd-head-action" aria-label="关闭" />
            </div>
          </header>

          {scope && view !== 'manual' && (
            <div className="cd-scope-row">
              <SegmentedControl
                label="安装范围"
                value={scope.value}
                onValueChange={scope.onChange}
                options={SCOPE_OPTIONS}
                className="cd-scope-seg"
              />
              {scope.value === 'project' && (
                <HoverTip content={scope.projectDir || '选择项目目录'}>
                  <button
                    type="button"
                    className="cd-folder-picker"
                    aria-label="选择项目目录"
                    onClick={scope.onPickProjectDir}
                  >
                    <FolderOpen size={14} strokeWidth={1.8} aria-hidden="true" />
                    <code>{scope.projectDir || '选择项目目录'}</code>
                  </button>
                </HoverTip>
              )}
            </div>
          )}

          <div className="cd-body">
            {error ? (
              <InlineErrorNotice
                className="tp-links-error cd-error"
                message={error}
                source={errorSource}
                errorCode={errorCode}
              />
            ) : items === null ? (
              <p className="tp-links-empty cd-loading">
                <LoaderCircle className="tp-spin" aria-hidden="true" />
                {loadingLabel}
              </p>
            ) : view === 'main' ? (
              <div className="cd-view" key="main">
                {mainItems.length === 0 ? (
                  <div className="tp-links-empty cd-empty">
                    <span>本机未找到支持的客户端。</span>
                    {emptyFallbackAction && (
                      <Button
                        type="button"
                        variant="default"
                        size="sm"
                        onClick={(event) => emptyFallbackAction.onClick(event.currentTarget)}
                      >
                        {emptyFallbackAction.label}
                      </Button>
                    )}
                  </div>
                ) : (
                  <ul className="tp-links cd-list">
                    {mainItems.map(renderClientRow)}
                  </ul>
                )}
                {hasDiscoverContent ? (
                  <button
                    type="button"
                    className="cd-entry-btn"
                    disabled={applying}
                    onClick={() => {
                      setShowMissing(false);
                      setView('discover');
                    }}
                  >
                    <span className="cd-entry-icon" aria-hidden="true">
                      <Plus size={15} strokeWidth={1.9} />
                    </span>
                    <span className="cd-entry-label">{discoverLabel}</span>
                    <ChevronRight size={14} strokeWidth={1.9} className="cd-entry-chevron" aria-hidden="true" />
                  </button>
                ) : hasManualCapability ? (
                  <button
                    type="button"
                    className="cd-entry-btn"
                    disabled={applying}
                    onClick={() => {
                      setManualBackView('main');
                      setManualError('');
                      setView('manual');
                    }}
                  >
                    <span className="cd-entry-icon" aria-hidden="true">
                      <Plus size={15} strokeWidth={1.9} />
                    </span>
                    <span className="cd-entry-label">手动配置</span>
                    <ChevronRight size={14} strokeWidth={1.9} className="cd-entry-chevron" aria-hidden="true" />
                  </button>
                ) : null}
              </div>
            ) : view === 'discover' ? (
              <div className="cd-view" key="discover">
                {discoverFound.length > 0 ? (
                  <ul className="tp-links cd-list">
                    {discoverFound.map(renderClientRow)}
                  </ul>
                ) : (
                  <p className="cd-discover-empty">未检测到其他客户端。</p>
                )}

                {showMissing && discoverMissing.length > 0 && (
                  <ul className="tp-links cd-list cd-missing-list">
                    {discoverMissing.map(renderClientRow)}
                  </ul>
                )}

                {(discoverMissing.length > 0 || hasManualCapability) && (
                  <div className="cd-sub-actions">
                    {discoverMissing.length > 0 && (
                      <button
                        type="button"
                        className="cd-ghost-action cd-ghost-hang"
                        onClick={() => setShowMissing((prev) => !prev)}
                      >
                        {showMissing ? '收起未检测到' : '显示未检测到'}
                      </button>
                    )}
                    {hasManualCapability && (
                      <button
                        type="button"
                        className={discoverMissing.length > 0 ? 'cd-ghost-action' : 'cd-ghost-action cd-ghost-hang'}
                        onClick={() => {
                          setManualBackView('discover');
                          setManualError('');
                          setView('manual');
                        }}
                      >
                        手动配置
                      </button>
                    )}
                  </div>
                )}
              </div>
            ) : (
              <div className="cd-view cd-manual-stack" key="manual">
                {manualConfig?.onAddCustomFile && (
                  <form className="cd-manual-block" onSubmit={(event) => void handleAddCustomFile(event)}>
                    <label className="cd-manual-label" htmlFor="cd-custom-config-path">
                      {manualConfig.pathLabel || '配置文件路径'}
                    </label>
                    <div className="cd-manual-row">
                      <div className="cd-input-wrap">
                        <input
                          id="cd-custom-config-path"
                          type="text"
                          className="cd-input-bare"
                          value={manualPath}
                          placeholder={manualConfig.pathPlaceholder || '选择或粘贴 JSON / TOML / YAML 路径'}
                          disabled={manualAdding}
                          onChange={(event) => {
                            setManualPath(event.target.value);
                            if (manualError) setManualError('');
                          }}
                        />
                        {manualConfig.onBrowseFile && (
                          <HoverTip content="浏览配置文件">
                            <button
                              type="button"
                              className="cd-input-folder"
                              aria-label="选择配置文件"
                              disabled={manualAdding}
                              onClick={() => void handleBrowseFile()}
                            >
                              <FolderOpen size={15} strokeWidth={1.8} aria-hidden="true" />
                            </button>
                          </HoverTip>
                        )}
                      </div>
                      <Button
                        type="submit"
                        variant="default"
                        size="sm"
                        reserveLabel="添加中"
                        disabled={!manualPath.trim() || manualAdding}
                      >
                        {manualAdding ? '添加中' : '添加'}
                      </Button>
                    </div>
                    {manualError && (
                      <p className="cd-manual-error" role="alert">
                        {manualError}
                      </p>
                    )}
                  </form>
                )}

                {manualConfig?.snippet && (
                  <div className="cd-manual-block">
                    <div className="cd-manual-label-row">
                      <span className="cd-manual-label">
                        {manualConfig.snippetLabel || '标准配置片段'}
                      </span>
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        className="cd-copy-btn"
                        reserveLabel="已复制"
                        onClick={() => void handleCopySnippet()}
                      >
                        {copied ? (
                          <Check size={13} strokeWidth={2} aria-hidden="true" />
                        ) : (
                          <Copy size={13} strokeWidth={1.8} aria-hidden="true" />
                        )}
                        {copied ? '已复制' : '复制'}
                      </Button>
                    </div>
                    <pre className="cd-manual-pre">
                      <code>{manualConfig.snippet}</code>
                    </pre>
                  </div>
                )}
              </div>
            )}
          </div>

          <footer className="cd-footer">
            {view === 'manual' ? (
              <Button type="button" variant="outline" size="sm" onClick={goBack}>
                返回
              </Button>
            ) : (
              <>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={applying}
                  onClick={onClose}
                >
                  {cancelLabel}
                </Button>
                {retryMode ? (
                  <Button
                    type="button"
                    variant="danger"
                    size="sm"
                    reserveLabel="重试中"
                    disabled={applying}
                    onClick={() => void handleApply(true)}
                  >
                    {applying ? '重试中' : '重试失败项'}
                  </Button>
                ) : (
                  <Button
                    type="button"
                    variant="default"
                    size="sm"
                    reserveLabel={applyingLabel}
                    disabled={applying || !canApply}
                    onClick={() => void handleApply(false)}
                  >
                    {applying ? applyingLabel : primaryActionLabel}
                  </Button>
                )}
              </>
            )}
          </footer>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
