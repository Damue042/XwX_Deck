import * as React from 'react';
import {
  ChevronDown,
  ChevronRight,
  ChevronUp,
  ChevronsUpDown,
  CircleHelp,
  Ellipsis,
  LoaderCircle,
  Trash2,
} from 'lucide-react';
import { Dialog } from '@base-ui/react/dialog';
import { Menu } from '@base-ui/react/menu';
import { Popover } from '@base-ui/react/popover';
import type {
  ConfigSyncDiffRequest,
  ConfigSyncDiffResult,
  ConfigSyncIssue,
  ConfigSyncPreview,
  ConfigSyncPreviewEntry,
  ConfigSyncProfile,
  ConfigSyncProfilesConfig,
  ConfigSyncProgress,
  ConfigSyncTargets,
  ConfigSyncWorkspaceSuggestion,
} from '@/bridge/types';
import { useBridge } from '@/bridge/store';
import { openDiagnosticFeedback, showToast, showErrorToast } from '@/lib/toast';
import { ConfigurationDeleteAction } from '@/components/ui/configuration-delete-action';
import { DialogCloseButton } from '@/components/ui/dialog-close-button';
import { t } from '@/lib/i18n';
import { Tabs } from '@/components/ui/tabs';
import { Button } from '@/components/ui/button';
import { Group } from '@/components/ui/group';
import { SearchInput } from '@/components/ui/search-input';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { RefreshButton } from '@/components/ui/refresh-button';
import { DirectoryPicker } from '@/components/ui/directory-picker';
import { OverflowTabs } from '@/components/ui/overflow-tabs';
import { WindowedList } from '@/components/ui/windowed-list';
import { HoverTip } from '@/components/ui/help-label';
import { usePageScroll, useScrollFade, useScrollFadeRef } from '@/lib/usePageScroll';
import { prefersReducedMotion, useDisclosureMotion } from '@/lib/motion';
import { normalizeErrorMessage } from '../../../shared/errors';
import { SyncSettingsSheet, type SyncSettingsPatch } from './SyncSettingsSheet';
import {
  buildSplitPairs,
  buildSyncDiff,
  type DiffTextSegment,
  type SyncDiffModel,
  type SyncDiffRow,
} from './syncDiff';

interface Props {
  readonly active: boolean;
}

const DEFAULT_PROFILE_NAME = '新配置';
const DEFAULT_SOURCES: readonly string[] = [];
const SOURCE_SLOT_PLACEHOLDERS = ['{workspace}/AICodingConfig'] as const;
const DEFAULT_TARGET = '';

function syncProblemSide(entry: ConfigSyncPreviewEntry): 'source' | 'local' | null {
  if (entry.kind !== 'blocked') return null;
  if (entry.sourcePath && !entry.targetPath) return 'source';
  if (entry.targetPath && !entry.sourcePath) return 'local';
  switch (entry.reasonCode) {
    case 'invalid-source':
    case 'ambiguous-output':
      return 'source';
    case 'non-regular-target':
    case 'read-only':
    case 'file-busy':
    case 'permission-denied':
    case 'concurrent-change':
    case 'parent-link':
    case 'write-failed':
    case 'remove-failed':
      return 'local';
    default:
      return null;
  }
}

interface SyncOpenableFile {
  readonly side: 'source' | 'local';
  readonly label: '打开源文件' | '打开本地文件';
  readonly shortLabel: '源文件' | '本地文件';
  readonly path: string;
}

type SyncDiffLoadState =
  | { readonly status: 'loading' }
  | { readonly status: 'ready'; readonly data: ConfigSyncDiffResult; readonly model: SyncDiffModel }
  | { readonly status: 'error'; readonly message: string }
  | { readonly status: 'unsupported' };

function diffBasename(relativePath: string): string {
  return relativePath.split('/').pop() || relativePath;
}

function resolveOpenableFiles(
  entry: ConfigSyncPreviewEntry,
  diffData?: ConfigSyncDiffResult | null,
): readonly SyncOpenableFile[] {
  const sourcePath = diffData !== undefined
    ? (diffData?.sourcePath || undefined)
    : (entry.kind === 'remove' ? undefined : entry.sourcePath);
  const targetPath = diffData !== undefined
    ? (diffData?.targetPath || undefined)
    : (entry.kind === 'add' ? undefined : entry.targetPath);

  const out: SyncOpenableFile[] = [];
  if (sourcePath && (!targetPath || syncPathKey(sourcePath) !== syncPathKey(targetPath))) {
    out.push({ side: 'source', label: '打开源文件', shortLabel: '源文件', path: sourcePath });
  }
  if (targetPath) {
    out.push({ side: 'local', label: '打开本地文件', shortLabel: '本地文件', path: targetPath });
  }
  return out;
}

function renderDiffSegments(
  segments: readonly DiffTextSegment[],
  highlightClass: 'diff-hi-add' | 'diff-hi-del' | null,
): React.ReactNode {
  if (segments.length === 0) return '\u00A0';
  return segments.map((seg, idx) =>
    highlightClass && seg.changed
      ? <span key={idx} className={highlightClass}>{seg.text}</span>
      : <React.Fragment key={idx}>{seg.text}</React.Fragment>
  );
}

function SyncBlockedDetail({
  entry,
  detail,
  openingPath,
  disabled,
  onOpen,
}: {
  readonly entry: ConfigSyncPreviewEntry;
  readonly detail: string;
  readonly openingPath: string | null;
  readonly disabled: boolean;
  readonly onOpen: (path: string, label: '源文件' | '本地文件') => void;
}): React.ReactElement {
  const problemSide = syncProblemSide(entry);
  const items: Array<{ readonly side: 'source' | 'local'; readonly label: '源文件' | '本地文件'; readonly path: string }> = [];
  if (entry.sourcePath) {
    items.push({ side: 'source', label: '源文件', path: entry.sourcePath });
  }
  if (entry.targetPath && (!entry.sourcePath || syncPathKey(entry.sourcePath) !== syncPathKey(entry.targetPath))) {
    items.push({ side: 'local', label: '本地文件', path: entry.targetPath });
  }
  return (
    <div className="sync-blocked-detail">
      <p className="sync-blocked-reason">{detail}</p>
      {items.length > 0 && (
        <div className="sync-blocked-links">
          {items.map(item => {
            const opening = openingPath === item.path;
            return (
              <button
                key={item.side}
                type="button"
                className="sync-blocked-file-row"
                data-problem={problemSide === item.side ? 'true' : undefined}
                aria-label={`打开${item.label}`}
                title={item.path}
                disabled={disabled || opening}
                aria-busy={opening || undefined}
                onClick={() => onOpen(item.path, item.label)}
              >
                <span className="bf-label">{item.label}</span>
                <code className="bf-path">{item.path}</code>
                <span className="bf-action">
                  {opening ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" /> : '打开'}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

function SyncUnifiedDiffRow({
  row,
  singleGutter,
}: {
  readonly row: SyncDiffRow;
  readonly singleGutter: 'add' | 'del' | null;
}): React.ReactElement {
  const sign = row.type === 'add' ? '+' : row.type === 'del' ? '-' : ' ';
  const hiClass = row.type === 'add' ? 'diff-hi-add' : row.type === 'del' ? 'diff-hi-del' : null;
  return (
    <div className={`udiff-row ${row.type}`}>
      {singleGutter ? (
        <span className="udiff-ln">{singleGutter === 'add' ? (row.newLn ?? '') : (row.oldLn ?? '')}</span>
      ) : (
        <>
          <span className="udiff-ln">{row.oldLn ?? ''}</span>
          <span className="udiff-ln">{row.newLn ?? ''}</span>
        </>
      )}
      <span className="udiff-sign" aria-hidden="true">{sign}</span>
      <span className="udiff-code">{renderDiffSegments(row.segments, hiClass)}</span>
    </div>
  );
}

function SyncUnifiedDiffView({
  entryKey,
  model,
  truncated,
  unfoldedFolds,
  onUnfold,
}: {
  readonly entryKey: string;
  readonly model: SyncDiffModel;
  readonly truncated: boolean;
  readonly unfoldedFolds: ReadonlySet<string>;
  readonly onUnfold: (foldKey: string) => void;
}): React.ReactElement {
  const scrollFadeRef = useScrollFadeRef('y', 16, 20);
  return (
    <div ref={scrollFadeRef} className="udiff-scroll">
      <div className={model.singleGutter ? 'udiff single-gutter' : 'udiff'}>
        {model.blocks.map(block => {
          if (block.type === 'hunk') {
            return (
              <div key={block.id} className="hunk-anchor">
                {block.rows.map((row, idx) => (
                  <SyncUnifiedDiffRow key={`${block.id}-${idx}`} row={row} singleGutter={model.singleGutter} />
                ))}
              </div>
            );
          }
          const foldKey = `${entryKey}:${block.id}`;
          const isOpen = unfoldedFolds.has(foldKey);
          const eagerRows = isOpen || block.rows.length <= 200;
          return (
            <React.Fragment key={block.id}>
              {!isOpen && (
                <button
                  type="button"
                  className="diff-fold-btn"
                  aria-expanded={false}
                  onClick={() => onUnfold(foldKey)}
                >
                  <ChevronsUpDown size={13} aria-hidden="true" />
                  <span>展开未变更的 {block.collapsedLines} 行</span>
                </button>
              )}
              <div className="diff-fold-reveal" data-open={isOpen ? 'true' : 'false'}>
                <div className="diff-fold-reveal-inner">
                  {eagerRows && block.rows.map((row, idx) => (
                    <SyncUnifiedDiffRow key={`${block.id}-${idx}`} row={row} singleGutter={model.singleGutter} />
                  ))}
                </div>
              </div>
            </React.Fragment>
          );
        })}
        {truncated && (
          <p className="sync-diff-foot-note">文件超过 256 KB，仅展示前 256 KB 差异</p>
        )}
      </div>
    </div>
  );
}

function SyncInlineFloatActions({
  files,
  disabled,
  openingPath,
  onOpenSbs,
  onOpenFile,
  onMenuOpenChange,
}: {
  readonly files: readonly SyncOpenableFile[];
  readonly disabled: boolean;
  readonly openingPath: string | null;
  readonly onOpenSbs: () => void;
  readonly onOpenFile: (path: string, label: '源文件' | '本地文件') => void;
  readonly onMenuOpenChange: (open: boolean) => void;
}): React.ReactElement {
  return (
    <div className="diff-float-actions" role="group" aria-label="差异操作">
      <HoverTip content="并排查看差异" side="top">
        <button type="button" className="diff-float-btn" disabled={disabled} onClick={onOpenSbs}>
          并排
        </button>
      </HoverTip>
      {files.length >= 2 ? (
        <Menu.Root onOpenChange={onMenuOpenChange}>
          <Menu.Trigger
            type="button"
            className="diff-float-btn diff-float-more"
            aria-label="更多文件操作"
            title="打开文件"
            disabled={disabled}
          >
            <Ellipsis size={14} aria-hidden="true" />
          </Menu.Trigger>
          <Menu.Portal>
            <Menu.Positioner
              className="conversation-header-menu-positioner"
              side="bottom"
              align="end"
              sideOffset={6}
              collisionPadding={12}
            >
              <Menu.Popup className="conversation-header-menu provider-menu sync-diff-file-menu">
                {files.map(file => (
                  <Menu.Item
                    key={file.side}
                    className="conversation-header-menu-item"
                    title={file.path}
                    disabled={disabled || openingPath === file.path}
                    onClick={() => onOpenFile(file.path, file.shortLabel)}
                  >
                    {file.label}
                  </Menu.Item>
                ))}
              </Menu.Popup>
            </Menu.Positioner>
          </Menu.Portal>
        </Menu.Root>
      ) : files.length === 1 ? (
        <HoverTip content={files[0].path} side="top">
          <button
            type="button"
            className="diff-float-btn"
            disabled={disabled || openingPath === files[0].path}
            onClick={() => onOpenFile(files[0].path, files[0].shortLabel)}
          >
            {files[0].label}
          </button>
        </HoverTip>
      ) : null}
    </div>
  );
}

function SyncInlineDiffPanel({
  entry,
  entryKey,
  loadState,
  unfoldedFolds,
  openingPath,
  disabled,
  onUnfold,
  onRetry,
  onOpenSbs,
  onOpenFile,
}: {
  readonly entry: ConfigSyncPreviewEntry;
  readonly entryKey: string;
  readonly loadState: SyncDiffLoadState | undefined;
  readonly unfoldedFolds: ReadonlySet<string>;
  readonly openingPath: string | null;
  readonly disabled: boolean;
  readonly onUnfold: (foldKey: string) => void;
  readonly onRetry: () => void;
  readonly onOpenSbs: () => void;
  readonly onOpenFile: (path: string, label: '源文件' | '本地文件') => void;
}): React.ReactElement {
  const [menuOpen, setMenuOpen] = React.useState(false);
  const diffData = loadState?.status === 'ready' ? loadState.data : undefined;
  const files = React.useMemo(() => resolveOpenableFiles(entry, diffData), [entry, diffData]);

  const renderStateFileLinks = () => files.length > 0 && (
    <div className="sync-diff-state-actions">
      {files.map(file => (
        <HoverTip key={file.side} content={file.path} side="top">
          <button
            type="button"
            className="diff-link-btn"
            disabled={disabled || openingPath === file.path}
            onClick={() => onOpenFile(file.path, file.shortLabel)}
          >
            {file.label}
          </button>
        </HoverTip>
      ))}
    </div>
  );

  let content: React.ReactNode;
  if (!loadState || loadState.status === 'loading') {
    content = <div className="sync-diff-state">正在读取文件差异…</div>;
  } else if (loadState.status === 'error') {
    content = (
      <div className="sync-diff-state is-error">
        <span>无法读取文件差异：{loadState.message}</span>
        <div className="sync-diff-state-actions">
          <button type="button" className="diff-link-btn" disabled={disabled} onClick={onRetry}>重试</button>
          {files.map(file => (
            <HoverTip key={file.side} content={file.path} side="top">
              <button
                type="button"
                className="diff-link-btn"
                disabled={disabled || openingPath === file.path}
                onClick={() => onOpenFile(file.path, file.shortLabel)}
              >
                {file.label}
              </button>
            </HoverTip>
          ))}
        </div>
      </div>
    );
  } else if (loadState.status === 'unsupported') {
    content = (
      <div className="sync-diff-state">
        {entry.detail && <span>{entry.detail}</span>}
        {renderStateFileLinks()}
      </div>
    );
  } else if (loadState.data.binary) {
    content = (
      <div className="sync-diff-state">
        <span>二进制文件，暂不支持文本差异预览</span>
        {renderStateFileLinks()}
      </div>
    );
  } else if (loadState.model.blocks.length === 0) {
    const emptyMessage = loadState.model.eolOnlyChange
      ? '仅换行符不同，其余正文一致'
      : loadState.data.identical || entry.kind === 'adopt'
        ? '本地文件与同步内容一致，本次仅纳入同步管理'
        : entry.detail
          ? entry.detail
          : loadState.data.sourceText === '' && loadState.data.targetText == null
            ? '空白文件'
            : '该项无文本内容差异';
    content = (
      <div className="sync-diff-state">
        <span>{emptyMessage}</span>
        {renderStateFileLinks()}
      </div>
    );
  } else {
    content = (
      <>
        <SyncInlineFloatActions
          files={files}
          disabled={disabled}
          openingPath={openingPath}
          onOpenSbs={onOpenSbs}
          onOpenFile={onOpenFile}
          onMenuOpenChange={setMenuOpen}
        />
        <SyncUnifiedDiffView
          entryKey={entryKey}
          model={loadState.model}
          truncated={Boolean(loadState.data.truncated)}
          unfoldedFolds={unfoldedFolds}
          onUnfold={onUnfold}
        />
      </>
    );
  }

  return (
    <div className="inline-diff-well" data-menu-open={menuOpen ? 'true' : undefined}>
      {content}
    </div>
  );
}

function SyncSplitPairCells({
  left,
  right,
  hunkAnchorIndex,
  flashing,
}: {
  readonly left: SyncDiffRow | null;
  readonly right: SyncDiffRow | null;
  readonly hunkAnchorIndex?: number;
  readonly flashing?: boolean;
}): React.ReactElement {
  const leftCls = left ? (left.type === 'del' ? 'del' : 'ctx') : 'empty';
  const rightCls = right ? (right.type === 'add' ? 'add' : 'ctx') : 'empty';
  const leftLnClass = `sbs-ln old ${leftCls}${hunkAnchorIndex !== undefined ? ' hunk-anchor' : ''}${flashing ? ' hunk-flash' : ''}`;
  return (
    <>
      <span className={leftLnClass} data-sbs-hunk={hunkAnchorIndex}>{left ? (left.oldLn ?? '') : ''}</span>
      <span className={`sbs-cell ${leftCls}`}>
        {left ? renderDiffSegments(left.segments, left.type === 'del' ? 'diff-hi-del' : null) : '\u00A0'}
      </span>
      <span className={`sbs-ln new ${rightCls}`}>{right ? (right.newLn ?? '') : ''}</span>
      <span className={`sbs-cell ${rightCls}`}>
        {right ? renderDiffSegments(right.segments, right.type === 'add' ? 'diff-hi-add' : null) : '\u00A0'}
      </span>
    </>
  );
}

function SyncSideBySideDialog({
  open,
  entry,
  entryKey,
  kindLabel,
  kindClass,
  diffData,
  model,
  unfoldedFolds,
  openingPath,
  disabled,
  onOpenChange,
  onUnfold,
  onOpenFile,
}: {
  readonly open: boolean;
  readonly entry: ConfigSyncPreviewEntry | null;
  readonly entryKey: string;
  readonly kindLabel: string;
  readonly kindClass: string;
  readonly diffData: ConfigSyncDiffResult | null;
  readonly model: SyncDiffModel | null;
  readonly unfoldedFolds: ReadonlySet<string>;
  readonly openingPath: string | null;
  readonly disabled: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onUnfold: (foldKey: string) => void;
  readonly onOpenFile: (path: string, label: '源文件' | '本地文件') => void;
}): React.ReactElement {
  const bodyRef = React.useRef<HTMLDivElement>(null);
  const [hunkIndex, setHunkIndex] = React.useState(0);
  const [flashState, setFlashState] = React.useState<{ readonly index: number; readonly seq: number } | null>(null);
  useScrollFade(bodyRef, { axis: 'y', deps: [open, entryKey, unfoldedFolds.size] });

  React.useEffect(() => {
    setHunkIndex(0);
    setFlashState(null);
  }, [entryKey, open]);

  const files = React.useMemo(
    () => (entry ? resolveOpenableFiles(entry, diffData) : []),
    [entry, diffData],
  );

  const hunkCount = model?.hunkCount ?? 0;
  const jumpToHunk = React.useCallback((delta: -1 | 1) => {
    if (hunkCount <= 0) return;
    setHunkIndex(prev => {
      const next = (prev + delta + hunkCount) % hunkCount;
      setFlashState(cur => ({ index: next, seq: (cur?.seq ?? 0) + 1 }));
      const target = bodyRef.current?.querySelector<HTMLElement>(`[data-sbs-hunk="${next}"]`);
      target?.scrollIntoView({
        behavior: prefersReducedMotion() ? 'auto' : 'smooth',
        block: 'center',
      });
      return next;
    });
  }, [hunkCount]);

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Backdrop className="setup-card-backdrop" />
        <Dialog.Popup className="sync-diff-modal">
          {entry && model && (
            <>
              <div className="sync-diff-modal-head">
                <div className="sync-diff-modal-title-group">
                  <div className="sync-diff-modal-title-row">
                    <Dialog.Title className="sync-diff-modal-title">{diffBasename(entry.relativePath)}</Dialog.Title>
                    <span className={`pv-kind ${kindClass}`}>{kindLabel}</span>
                  </div>
                  <code className="sync-diff-modal-path" title={entry.relativePath}>{entry.relativePath}</code>
                </div>
                <div className="sync-diff-modal-actions">
                  {hunkCount > 0 && (
                    <div className="sync-hunk-nav" role="group" aria-label="改动块导航">
                      <HoverTip content="上一处改动" side="bottom">
                        <button
                          type="button"
                          className="sync-hunk-btn"
                          aria-label="上一处改动"
                          disabled={hunkCount <= 1}
                          onClick={() => jumpToHunk(-1)}
                        >
                          <ChevronUp size={14} aria-hidden="true" />
                        </button>
                      </HoverTip>
                      <span className="sync-hunk-count">{hunkIndex + 1} / {hunkCount}</span>
                      <HoverTip content="下一处改动" side="bottom">
                        <button
                          type="button"
                          className="sync-hunk-btn"
                          aria-label="下一处改动"
                          disabled={hunkCount <= 1}
                          onClick={() => jumpToHunk(1)}
                        >
                          <ChevronDown size={14} aria-hidden="true" />
                        </button>
                      </HoverTip>
                    </div>
                  )}
                  {files.length > 0 && (
                    <div className="sync-diff-modal-links">
                      {files.map(file => (
                        <HoverTip key={file.side} content={file.path} side="bottom">
                          <button
                            type="button"
                            className="diff-link-btn"
                            disabled={disabled || openingPath === file.path}
                            onClick={() => onOpenFile(file.path, file.shortLabel)}
                          >
                            {file.label}
                          </button>
                        </HoverTip>
                      ))}
                    </div>
                  )}
                  <DialogCloseButton aria-label="关闭并排对比" />
                </div>
              </div>
              <div ref={bodyRef} className="sync-diff-modal-body">
                <div className="sbs-wrap">
                  <div className="sbs-grid">
                    <div className="sbs-head old">{entry.kind === 'add' ? '本地（尚不存在）' : '本地当前'}</div>
                    <div className="sbs-head new">{entry.kind === 'remove' ? '同步后（将移除）' : '同步写入'}</div>
                    {model.blocks.map(block => {
                      if (block.type === 'hunk') {
                        const pairs = buildSplitPairs(block.rows);
                        return (
                          <React.Fragment key={block.id}>
                            {pairs.map((pair, idx) => (
                              <SyncSplitPairCells
                                key={`${block.id}-${idx}-${idx === 0 && flashState?.index === block.hunkIndex ? flashState.seq : 0}`}
                                left={pair.left}
                                right={pair.right}
                                hunkAnchorIndex={idx === 0 ? block.hunkIndex : undefined}
                                flashing={idx === 0 && flashState?.index === block.hunkIndex}
                              />
                            ))}
                          </React.Fragment>
                        );
                      }
                      const foldKey = `${entryKey}:${block.id}`;
                      const isOpen = unfoldedFolds.has(foldKey);
                      const pairs = isOpen || block.rows.length <= 200 ? buildSplitPairs(block.rows) : [];
                      return (
                        <React.Fragment key={block.id}>
                          {!isOpen && (
                            <div className="sbs-fold-row">
                              <button
                                type="button"
                                className="diff-fold-btn"
                                aria-expanded={false}
                                onClick={() => onUnfold(foldKey)}
                              >
                                <ChevronsUpDown size={13} aria-hidden="true" />
                                <span>展开未变更的 {block.collapsedLines} 行</span>
                              </button>
                            </div>
                          )}
                          <div className="sbs-fold-extra" data-open={isOpen ? 'true' : 'false'}>
                            <div className="sbs-fold-extra-inner">
                              {pairs.map((pair, idx) => (
                                <SyncSplitPairCells key={`${block.id}-${idx}`} left={pair.left} right={pair.right} />
                              ))}
                            </div>
                          </div>
                        </React.Fragment>
                      );
                    })}
                  </div>
                </div>
                {diffData?.truncated && (
                  <p className="sync-diff-foot-note">文件超过 256 KB，仅展示前 256 KB 差异</p>
                )}
              </div>
            </>
          )}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function SyncDirectoryPicker({ path, placeholder, busy, className = '', ...props }:
  Omit<React.ComponentPropsWithoutRef<'button'>, 'children'> & {
    path: string;
    placeholder: string;
    busy?: boolean;
  }): React.ReactElement {
  const configured = !!path && !isWorkspaceTemplate(path);
  return <DirectoryPicker {...props} path={configured ? path : ''} placeholder={placeholder} template={!configured}
    busy={busy} className={className}
    title={configured ? path : t('选择 Client 或上级目录，自动识别配置来源和目标')}
  />;
}

// Brand marks for the sync-target toggles (24x24 filled paths aligned with Lobe Icons, colored via currentColor).
const CLAUDE_MARK = 'm4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z';
const CHATGPT_MARK = 'M22.282 9.821a6 6 0 0 0-.516-4.91 6.05 6.05 0 0 0-6.51-2.9A6.065 6.065 0 0 0 4.981 4.18a6 6 0 0 0-3.998 2.9 6.05 6.05 0 0 0 .743 7.097 5.98 5.98 0 0 0 .51 4.911 6.05 6.05 0 0 0 6.515 2.9A6 6 0 0 0 13.26 24a6.06 6.06 0 0 0 5.772-4.206 6 6 0 0 0 3.997-2.9 6.06 6.06 0 0 0-.747-7.073M13.26 22.43a4.48 4.48 0 0 1-2.876-1.04l.141-.081 4.779-2.758a.8.8 0 0 0 .392-.681v-6.737l2.02 1.168a.07.07 0 0 1 .038.052v5.583a4.504 4.504 0 0 1-4.494 4.494M3.6 18.304a4.47 4.47 0 0 1-.535-3.014l.142.085 4.783 2.759a.77.77 0 0 0 .78 0l5.843-3.369v2.332a.08.08 0 0 1-.033.062L9.74 19.95a4.5 4.5 0 0 1-6.14-1.646M2.34 7.896a4.5 4.5 0 0 1 2.366-1.973V11.6a.77.77 0 0 0 .388.677l5.815 3.354-2.02 1.168a.08.08 0 0 1-.071 0l-4.83-2.786A4.504 4.504 0 0 1 2.34 7.872zm16.597 3.855-5.833-3.387L15.119 7.2a.08.08 0 0 1 .071 0l4.83 2.791a4.494 4.494 0 0 1-.676 8.105v-5.678a.79.79 0 0 0-.407-.667m2.01-3.023-.141-.085-4.774-2.782a.78.78 0 0 0-.785 0L9.409 9.23V6.897a.07.07 0 0 1 .028-.061l4.83-2.787a4.5 4.5 0 0 1 6.68 4.66zm-12.64 4.135-2.02-1.164a.08.08 0 0 1-.038-.057V6.075a4.5 4.5 0 0 1 7.375-3.453l-.142.08L8.704 5.46a.8.8 0 0 0-.393.681zm1.097-2.365 2.602-1.5 2.607 1.5v2.999l-2.597 1.5-2.607-1.5Z';
const ANTIGRAVITY_MARK = 'M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z';
const KIRO_MARK = 'M4.594 6.677C6.67-2.226 18.746-2.211 21.16 6.632c.353 1.297 1.725 7.582-1.673 13.747-1.545 2.797-5.841 5.49-6.99 1.883C8.6 25.477 3.315 24.1 5.789 18.609l-.318.143c-3.57 1.305-3.863-1.208-3.173-2.513.45-.84.727-1.335.937-1.897.353-.975.458-1.568.593-2.498.27-1.837.277-3.607.765-5.167zm8.37.01a.92.92 0 00-.81.428c-.217.323-.33.825-.33 1.462 0 .705.15 1.89 1.14 1.89h.008c.757 0 1.214-.705 1.214-1.89 0-.622-.127-1.125-.367-1.455a1.014 1.014 0 00-.855-.435zm4.08 0a.92.92 0 00-.81.428c-.217.323-.33.825-.33 1.462 0 .705.15 1.89 1.14 1.89h.008c.757 0 1.215-.705 1.215-1.89 0-.622-.128-1.125-.368-1.455a1.014 1.014 0 00-.855-.435z';

function newProfileId(): string {
  return `profile-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

function defaultProfile(id: string): ConfigSyncProfile {
  return { id, name: DEFAULT_PROFILE_NAME, sources: [...DEFAULT_SOURCES], target: DEFAULT_TARGET, targets: { claude: true, codex: true, antigravity: false, kiro: false } };
}

function isWorkspaceTemplate(value: string): boolean {
  return /\{workspace\}/iu.test(value);
}

function profileNeedsSetup(profile: ConfigSyncProfile): boolean {
  const primarySource = profile.sources[0]?.trim() || '';
  const target = profile.target.trim();
  return !primarySource || isWorkspaceTemplate(primarySource) || !target || isWorkspaceTemplate(target);
}

function sourceDraftSlots(sources: readonly string[]): string[] {
  const slots = [...sources];
  while (slots.length < SOURCE_SLOT_PLACEHOLDERS.length) slots.push('');
  return slots;
}

function syncPathKey(value: string): string {
  const normalized = value.trim().replace(/\\/g, '/').replace(/\/+$/, '');
  return /^(?:[a-z]:|\/\/)/i.test(normalized) ? normalized.toLowerCase() : normalized;
}

function applyWorkspaceSuggestion(
  currentSources: readonly string[],
  selectedPath: string,
  suggestion: ConfigSyncWorkspaceSuggestion | undefined,
  selectedSourceIndex?: number
): string[] {
  const next = sourceDraftSlots(currentSources);
  const discovered = [suggestion?.primarySource]
    .filter((source): source is string => !!source);
  if (selectedSourceIndex !== undefined) {
    next[selectedSourceIndex] = discovered.some(source => syncPathKey(source) === syncPathKey(selectedPath))
      ? selectedPath : suggestion?.primarySource || selectedPath;
  }
  const seen = new Set<string>();
  return sourceDraftSlots([...next, ...discovered].filter(source => {
    const key = syncPathKey(source);
    if (!key || seen.has(key)) return false;
    seen.add(key);
    return true;
  }));
}

interface FixableSourceIssue {
  readonly kind: 'missing' | 'overlap';
  readonly sourcePath: string;
}

function extractFixableSourceIssue(
  reason: string | undefined,
  sources: readonly string[]
): FixableSourceIssue | null {
  if (!reason || sources.length === 0) return null;
  const cleanSources = sources.map(source => source.trim()).filter(Boolean);
  if (cleanSources.length === 0) return null;
  const matchSource = (candidate: string, allowDescendant: boolean): string | null => {
    const targetKey = syncPathKey(candidate);
    if (!targetKey) return null;
    const exact = cleanSources.find(source => syncPathKey(source) === targetKey);
    if (exact) return exact;
    if (!allowDescendant) return null;
    return cleanSources.find(source => {
      const sourceKey = syncPathKey(source);
      return sourceKey.length > 0 && targetKey.startsWith(`${sourceKey}/`);
    }) ?? null;
  };
  const missingMatch = reason.match(/^来源目录不存在[：:]\s*(.+)$/u);
  if (missingMatch) {
    const matched = matchSource(missingMatch[1], false);
    return matched ? { kind: 'missing', sourcePath: matched } : null;
  }
  const brokenLinkMatch = reason.match(/^符号链接目标不存在[：:]\s*(.+?)(?:（.*）)?$/u);
  if (brokenLinkMatch) {
    const matched = matchSource(brokenLinkMatch[1], true);
    return matched ? { kind: 'missing', sourcePath: matched } : null;
  }
  const overlapMatch = reason.match(/^来源目录不能与实际写入目录重叠[：:]\s*(.+?)(?:（.*）)?$/u);
  if (overlapMatch) {
    const matched = matchSource(overlapMatch[1], true);
    return matched ? { kind: 'overlap', sourcePath: matched } : null;
  }
  return null;
}

function targetLeaf(target: string): string {
  return target.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || '目标目录';
}

function previewFailureMessage(error: unknown): string {
  const reason = normalizeErrorMessage(error);
  return reason
    ? `无法计算同步差异：${reason}`
    : '无法计算同步差异：请检查来源和目标目录后重试';
}

type CompatibilityOutcome = 'tool-rules' | 'mcp-connections' | 'unsupported-settings';

const COMPATIBILITY_OUTCOMES: Record<CompatibilityOutcome, { readonly label: string; readonly detail: string }> = {
  'tool-rules': {
    label: '工具和调用规则',
    detail: '已转换为目标客户端可识别的说明，部分规则无法强制执行。'
  },
  'mcp-connections': {
    label: 'MCP 连接',
    detail: '会保留所需服务名称，连接和登录信息需要目标端已有配置。'
  },
  'unsupported-settings': {
    label: '其他设置',
    detail: '目标客户端不支持的设置会跳过，不影响文件同步。'
  }
};
const COMPATIBILITY_OUTCOME_ORDER: readonly CompatibilityOutcome[] = [
  'tool-rules',
  'mcp-connections'
];

function compatibilityOutcome(message: string): CompatibilityOutcome | null {
  if (/disable-model-invocation=false/u.test(message)) return null;
  if (/未知 frontmatter|未知字段|metadata|compatibility|description.*截断|按行截断|不属于.*标准字段/u.test(message)) {
    return 'unsupported-settings';
  }
  if (/mcpServers|MCP/u.test(message)) {
    return 'mcp-connections';
  }
  if (/mcpServers|MCP|permissionMode|allowed-tools|disallowedTools|工具|硬权限|sandbox|approval_policy|user-invocable|disable-model-invocation|Agent|agents|agent 依赖|委派|Task|initialPrompt/u.test(message)) {
    return 'tool-rules';
  }
  if (
    /未复制|未生成|未反向映射|未(?:自动|结构化)?转换|已省略|已忽略|已按模型能力调整|无等价字段|没有.*等价字段/u.test(message)
    || /无法安全映射|无法.*执行|不会执行|未按名称调用|未用于修改/u.test(message)
  ) {
    return 'unsupported-settings';
  }
  return null;
}

export function SyncPage({ active }: Props): React.ReactElement {
  const bridge = useBridge();
  const [config, setConfig] = React.useState<ConfigSyncProfilesConfig | null>(bridge.syncConfig);
  const [preview, setPreview] = React.useState<ConfigSyncPreview | null>(null);
  const srcListFadeRef = useScrollFadeRef('y');
  const page = React.useRef<HTMLElement>(null);
  const profileId = config?.activeProfileId ?? '';
  usePageScroll(page, profileId, active);
  const scrollByProfileRef = React.useRef(new Map<string, number>());
  const [views, setViews] = React.useState<Record<string, { query: string; filter: string; sourcesExpanded: boolean; scrollReset: number }>>({});
  const view = views[profileId] ?? { query: '', filter: 'all', sourcesExpanded: false, scrollReset: 0 };
  const updateView = (patch: Partial<{ query: string; filter: string; sourcesExpanded: boolean; scroll: number }>) => {
    const { scroll, ...rest } = patch;
    if (scroll !== undefined) scrollByProfileRef.current.set(profileId, scroll);
    if (Object.keys(rest).length > 0 || scroll === 0) {
      setViews(current => {
        const prev = current[profileId] ?? { query: '', filter: 'all', sourcesExpanded: false, scrollReset: 0 };
        return { ...current, [profileId]: { ...prev, ...rest, scrollReset: scroll === 0 ? prev.scrollReset + 1 : prev.scrollReset } };
      });
    }
  };
  const handleListScroll = React.useCallback((top: number) => {
    scrollByProfileRef.current.set(profileId, top);
  }, [profileId]);
  const listScrollTop = scrollByProfileRef.current.get(profileId) ?? 0;
  const [runIssues, setRunIssues] = React.useState<readonly ConfigSyncIssue[]>([]);
  const [runFailed, setRunFailed] = React.useState(false);
  const [runErrorDetail, setRunErrorDetail] = React.useState('');
  const [formOpen, setFormOpen] = React.useState(false);
  const profileFormRef = React.useRef<HTMLDivElement>(null);
  const prepareProfileForm = useDisclosureMotion(profileFormRef, formOpen);
  const [busyAction, setBusyAction] = React.useState<'save' | 'delete' | 'target' | 'switch' | null>(null);
  const [busyTarget, setBusyTarget] = React.useState<keyof ConfigSyncTargets | null>(null);
  const [running, setRunning] = React.useState(false);
  const [runProgress, setRunProgress] = React.useState<ConfigSyncProgress | null>(null);
  const progressId = React.useRef('');
  React.useEffect(() => {
    if (!running || !bridge.api.getConfigSyncProgress) return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    const read = async () => {
      try {
        const progress = await bridge.api.getConfigSyncProgress!();
        if (!cancelled && progress?.progressId === progressId.current) {
          setRunProgress(prev => (
            prev
            && prev.progressId === progress.progressId
            && prev.phase === progress.phase
            && prev.completed === progress.completed
            && prev.total === progress.total
          ) ? prev : progress);
        }
      } catch { /* The running request remains authoritative if progress is unavailable. */ }
      if (!cancelled) timer = setTimeout(read, 100);
    };
    void read();
    return () => { cancelled = true; clearTimeout(timer); };
  }, [running, bridge.api]);
  const [previewing, setPreviewing] = React.useState(false);
  const [openingPath, setOpeningPath] = React.useState<string | null>(null);
  const [choosingPath, setChoosingPath] = React.useState<string | null>(null);
  const [expandedEntryKey, setExpandedEntryKey] = React.useState<string | null>(null);
  const [mountedEntryKeys, setMountedEntryKeys] = React.useState<ReadonlySet<string>>(() => new Set());
  const [diffCache, setDiffCache] = React.useState<Record<string, SyncDiffLoadState>>({});
  const [unfoldedFolds, setUnfoldedFolds] = React.useState<ReadonlySet<string>>(() => new Set());
  const [sbsModal, setSbsModal] = React.useState<{
    readonly entryKey: string;
    readonly entry: ConfigSyncPreviewEntry;
    readonly kindLabel: string;
    readonly kindClass: string;
  } | null>(null);
  const initialPreviewStartedRef = React.useRef(false);
  const previewRequestRef = React.useRef(0);
  const previewGenRef = React.useRef(0);
  const diffInFlightRef = React.useRef(new Set<string>());
  const diffCacheRef = React.useRef(diffCache);
  diffCacheRef.current = diffCache;

  const resetDiffViewState = React.useCallback(() => {
    previewGenRef.current += 1;
    diffInFlightRef.current.clear();
    setExpandedEntryKey(null);
    setMountedEntryKeys(new Set());
    setDiffCache({});
    setUnfoldedFolds(new Set());
    setSbsModal(null);
  }, []);

  // Draft fields for the open profile form.
  const [draftName, setDraftName] = React.useState('');
  const [draftSources, setDraftSources] = React.useState<string[]>(sourceDraftSlots([]));
  const [draftTarget, setDraftTarget] = React.useState('');
  // Tracks a freshly-added-but-unsaved profile so Cancel can discard it.
  const pendingIdRef = React.useRef<string | null>(null);
  const previousIdRef = React.useRef<string | null>(null);
  const draftsRef = React.useRef(new Map<string, { name: string; sources: string[]; target: string }>());
  const guidedProfileIdsRef = React.useRef(new Set<string>());

  React.useEffect(() => { if (bridge.syncConfig) setConfig(prev => prev ?? bridge.syncConfig); }, [bridge.syncConfig]);

  const activeProfile = React.useCallback((cfg = config): ConfigSyncProfile | undefined => {
    return cfg?.profiles.find(p => p.id === cfg.activeProfileId) ?? cfg?.profiles[0];
  }, [config]);

  const refreshPreview = React.useCallback(async (
    cfg: ConfigSyncProfilesConfig,
    notifyFailure = true
  ) => {
    const requestId = ++previewRequestRef.current;
    setRunIssues([]);
    setRunFailed(false);
    setRunErrorDetail('');
    setPreviewing(true);
    try {
      const nextPreview = await bridge.api.previewConfigSync(cfg.activeProfileId === pendingIdRef.current ? cfg : {profileId:cfg.activeProfileId});
      if (requestId !== previewRequestRef.current) return false;
      setPreview(nextPreview);
      resetDiffViewState();
      return true;
    } catch (error) {
      if (requestId !== previewRequestRef.current) return false;
      const message = previewFailureMessage(error);
      setPreview({
        profileId: cfg.activeProfileId, add: 0, update: 0, remove: 0, adopt: 0,
        unchanged: 0, skipped: 0, blocked: 0, conflicts: 0, resolvable: 0, warnings: 0, entries: [], truncated: false,
        ready: false, message,
      });
      resetDiffViewState();
      if (notifyFailure) showToast(message, 'error');
      return false;
    } finally {
      if (requestId === previewRequestRef.current) setPreviewing(false);
    }
  }, [bridge.api, resetDiffViewState]);

  // Manual refresh: always re-compares the currently displayed profile.
  const handleRefresh = React.useCallback(() => {
    if (!config || running || busyAction || choosingPath) return;
    void refreshPreview(config);
  }, [config, running, busyAction, choosingPath, refreshPreview]);

  // Compute one initial preview when XwX Deck starts. Returning to this page or
  // refocusing the window keeps the existing preview; the user can refresh it
  // manually, while profile/config changes refresh explicitly below.
  React.useEffect(() => {
    if (!active || !config || initialPreviewStartedRef.current) return;
    initialPreviewStartedRef.current = true;
    void refreshPreview(config, false);
  }, [active, config, refreshPreview]);

  const openForm = React.useCallback((profile: ConfigSyncProfile) => {
    prepareProfileForm();
    guidedProfileIdsRef.current.add(profile.id);
    const draft = draftsRef.current.get(profile.id);
    setDraftName(draft?.name ?? profile.name ?? '');
    setDraftSources(sourceDraftSlots(draft?.sources ?? profile.sources));
    setDraftTarget(draft?.target ?? profile.target ?? '');
    setFormOpen(true);
  }, [prepareProfileForm]);

  const closeForm = React.useCallback(() => {
    prepareProfileForm();
    setFormOpen(false);
  }, [prepareProfileForm]);
  const rememberDraft = React.useCallback(() => {
    const profile = activeProfile();
    if (formOpen && profile) draftsRef.current.set(profile.id, {
      name: draftName, sources: [...draftSources], target: draftTarget,
    });
  }, [activeProfile, formOpen, draftName, draftSources, draftTarget]);

  React.useEffect(() => {
    if (!active || !config || formOpen) return;
    const profile = activeProfile(config);
    if (!profile || !profileNeedsSetup(profile) || guidedProfileIdsRef.current.has(profile.id)) return;
    guidedProfileIdsRef.current.add(profile.id);
    openForm(profile);
  }, [active, config, formOpen, activeProfile, openForm]);

  const selectProfile = React.useCallback((id: string) => {
    if (!config) return;
    if (id === config.activeProfileId) return;
    const profile = config.profiles.find(profile => profile.id === id);
    if (!profile) return;
    rememberDraft();
    const next = { ...config, activeProfileId: id };
    setPreview(null);
    resetDiffViewState();
    setConfig(next);
    openForm(profile);
    if (id === pendingIdRef.current) {
      void refreshPreview(next);
      return;
    }
    setPreviewing(true);
    setBusyAction('switch');
    previewRequestRef.current += 1;
    const persisted = { ...next, profiles: next.profiles.filter(profile => profile.id !== pendingIdRef.current) };
    void bridge.api.saveSyncConfig(persisted).then(saved => {
      const pending = next.profiles.filter(profile => profile.id === pendingIdRef.current);
      setConfig({ ...saved, profiles: [...saved.profiles, ...pending] });
      bridge.patch({ syncConfig: saved });
      void refreshPreview(saved);
    }).catch(() => {
      showToast('无法切换同步配置', 'error');
      void refreshPreview(next);
    }).finally(() => {
      setBusyAction(null);
    });
  }, [config, rememberDraft, openForm, bridge.api, bridge.patch, refreshPreview, resetDiffViewState]);

  // Clicking the selected profile opens its settings without resetting an open draft.
  const openEdit = React.useCallback((id: string) => {
    if (!config || formOpen) return;
    const profile = config.profiles.find(p => p.id === id);
    if (!profile) return;
    openForm(profile);
  }, [config, formOpen, openForm]);

  const addProfile = React.useCallback(() => {
    if (!config) return;
    rememberDraft();
    const pending = config.profiles.find(profile => profile.id === pendingIdRef.current);
    if (pending) {
      const next = { ...config, activeProfileId: pending.id };
      setConfig(next);
      openForm(pending);
      void refreshPreview(next);
      return;
    }
    previousIdRef.current = config.activeProfileId;
    const profile = defaultProfile(newProfileId());
    pendingIdRef.current = profile.id;
    const next = { ...config, profiles: [...config.profiles, profile], activeProfileId: profile.id };
    setConfig(next);
    openForm(profile);
    setPreview(null);
    void refreshPreview(next);
  }, [config, rememberDraft, openForm, refreshPreview]);

  const applyWorkspaceMetadata = React.useCallback((
    suggestion: ConfigSyncWorkspaceSuggestion | undefined,
    selectedTarget?: string
  ) => {
    if (selectedTarget !== undefined) {
      setDraftTarget(suggestion?.clientRoot || selectedTarget);
    } else if (
      suggestion?.clientRoot
      && (
        !draftTarget.trim()
        || isWorkspaceTemplate(draftTarget)
      )
    ) {
      setDraftTarget(suggestion.clientRoot);
    }
    if (
      suggestion?.workspaceRoot
      && (
        !draftName.trim()
        || draftName.trim() === DEFAULT_PROFILE_NAME
        || /^配置\s+\d+$/u.test(draftName.trim())
      )
    ) {
      setDraftName(targetLeaf(suggestion.workspaceRoot));
    }
  }, [draftName, draftTarget]);

  const chooseSource = React.useCallback(async (idx: number) => {
    if (choosingPath || busyAction || running) return;
    const actionKey = `source-${idx}`;
    setChoosingPath(actionKey);
    try {
      const dir = await bridge.api.chooseDirectory({ kind: 'config' });
      if (!dir) return;
      const suggestion = await bridge.api.discoverConfigSyncWorkspace({ selectedPath: dir }).catch(() => undefined);
      setDraftSources(previous => applyWorkspaceSuggestion(previous, dir, suggestion, idx));
      applyWorkspaceMetadata(suggestion);
    } catch {
      showToast('无法选择目录', 'error');
    } finally {
      setChoosingPath(null);
    }
  }, [bridge.api, choosingPath, busyAction, running, applyWorkspaceMetadata]);

  const removeSource = React.useCallback((idx: number) => {
    setDraftSources(prev => {
      if (prev.length <= 1) return [''];
      return prev.filter((_, i) => i !== idx);
    });
  }, []);

  const addSource = React.useCallback(async () => {
    if (choosingPath || busyAction || running) return;
    setChoosingPath('source-add');
    try {
      const dir = await bridge.api.chooseDirectory({ kind: 'config' });
      if (!dir) return;
      const suggestion = await bridge.api.discoverConfigSyncWorkspace({ selectedPath: dir }).catch(() => undefined);
      setDraftSources(previous => applyWorkspaceSuggestion(previous, dir, suggestion, previous.length));
      applyWorkspaceMetadata(suggestion);
    } catch {
      showToast('无法选择目录', 'error');
    } finally {
      setChoosingPath(null);
    }
  }, [bridge.api, choosingPath, busyAction, running, applyWorkspaceMetadata]);

  const chooseTarget = React.useCallback(async () => {
    if (choosingPath || busyAction || running) return;
    setChoosingPath('target');
    try {
      const dir = await bridge.api.chooseDirectory({ kind: 'config' });
      if (!dir) return;
      const suggestion = await bridge.api.discoverConfigSyncWorkspace({ selectedPath: dir }).catch(() => undefined);
      setDraftSources(previous => applyWorkspaceSuggestion(previous, dir, suggestion));
      applyWorkspaceMetadata(suggestion, dir);
    } catch {
      showToast('无法选择目录', 'error');
    } finally {
      setChoosingPath(null);
    }
  }, [bridge.api, choosingPath, busyAction, running, applyWorkspaceMetadata]);

  const collectDraft = React.useCallback((): ConfigSyncProfile | null => {
    const profile = activeProfile();
    if (!profile) return null;
    return {
      id: profile.id,
      name: draftName.trim() || profile.name || '未命名配置',
      sources: draftSources.map(s => s.trim()).filter(Boolean),
      target: draftTarget.trim(),
      targets: profile.targets,
    };
  }, [activeProfile, draftName, draftSources, draftTarget]);

  const persist = React.useCallback(async (cfg: ConfigSyncProfilesConfig, notifyPreviewFailure = true, saveDraftId?: string) => {
    const pending = cfg.profiles.filter(profile => profile.id === pendingIdRef.current && profile.id !== saveDraftId);
    const saved = await bridge.api.saveSyncConfig({ ...cfg, profiles: cfg.profiles.filter(profile => !pending.includes(profile)) });
    const local = { ...saved, profiles: [...saved.profiles, ...pending] };
    setConfig(local);
    bridge.patch({ syncConfig: saved });
    setPreview(null);
    void refreshPreview(local, notifyPreviewFailure);
    return local;
  }, [bridge.api, bridge.patch, refreshPreview]);

  // Settings save in order and always carry the latest choice, even if an earlier save is still running.
  const configRef = React.useRef(config);
  configRef.current = config;
  const bridgeSyncConfigRef = React.useRef(bridge.syncConfig);
  bridgeSyncConfigRef.current = bridge.syncConfig;
  const liveSyncUiRef = React.useRef({ active, running, busyAction });
  liveSyncUiRef.current = { active, running, busyAction };
  const settingsRef = React.useRef<SyncSettingsPatch | null>(null);
  const settingsQueue = React.useRef<Promise<boolean>>(Promise.resolve(true));
  const saveSettings = React.useCallback((patch: SyncSettingsPatch): Promise<boolean> => {
    settingsRef.current = { ...settingsRef.current, ...patch };
    setConfig(current => current && { ...current, ...patch });
    settingsQueue.current = settingsQueue.current.then(async () => {
      const latest = settingsRef.current;
      const base = configRef.current;
      if (!latest || !base) return true;
      try {
        await persist({ ...base, ...latest });
        if (settingsRef.current === latest) settingsRef.current = null;
        else setConfig(current => current && { ...current, ...settingsRef.current });
        return true;
      } catch (error) {
        showErrorToast('无法保存同步设置', error, 'sync-settings', {
          actionProps: { children: '重试', onClick: () => void saveSettings({}) }
        });
        return false;
      }
    });
    return settingsQueue.current;
  }, [persist]);

  React.useEffect(() => bridge.api.onConfigSyncAuto?.(event => {
    const current = configRef.current;
    const name = current?.profiles.find(profile => profile.id === event.profileId)?.name ?? '';
    const isActive = current?.activeProfileId === event.profileId;
    if (event.error !== undefined) {
      if (isActive) setRunFailed(true);
      showToast(`自动同步失败：${normalizeErrorMessage(event.error).split(/\r?\n/, 1)[0]}`, 'error', `sync-auto:${event.profileId}`);
      return;
    }
    const result = event.result;
    if (isActive) {
      setPreview(result.preview);
      resetDiffViewState();
      setRunIssues(result.issues);
      setRunFailed(result.status === 'failed' || result.failed > 0);
    }
    if (result.failed > 0 || result.status === 'failed') {
      showToast(`${name} 自动同步有 ${result.failed} 项未完成`, 'error', `sync-auto:${event.profileId}`);
    } else if (result.completed > 0) {
      showToast(`${name} 已自动同步 ${result.completed} 项`, 'success', `sync-auto:${event.profileId}`);
    }
  }), [bridge.api, resetDiffViewState]);
  // Target switches follow the active profile.
  const toggleTarget = React.useCallback(async (key: keyof ConfigSyncTargets) => {
    if (!config || busyAction || running) return;
    const current = activeProfile();
    if (!current) return;
    const nextTargets: ConfigSyncTargets = { ...current.targets, [key]: !current.targets[key] };
    const next = {
      ...config,
      profiles: config.profiles.map(p => p.id === current.id ? { ...p, targets: nextTargets } : p),
    };
    if (current.id === pendingIdRef.current) {
      setConfig(next);
      void refreshPreview(next);
      return;
    }
    setBusyAction('target');
    setBusyTarget(key);
    try {
      await persist(next);
    } catch {
      showToast('无法更新同步目标', 'error');
    } finally {
      setBusyTarget(null);
      setBusyAction(null);
    }
  }, [config, activeProfile, persist, busyAction, running, refreshPreview]);

  const handleSave = React.useCallback(async () => {
    if (!config) return;
    const draft = collectDraft();
    if (!draft) return;
    const next = { ...config, profiles: config.profiles.map(p => p.id === draft.id ? draft : p) };
    setBusyAction('save');
    try {
      await persist(next, true, draft.id);
      draftsRef.current.delete(draft.id);
      if (pendingIdRef.current === draft.id) {
        pendingIdRef.current = null;
        previousIdRef.current = null;
      }
      closeForm();
      showToast('同步配置已保存', 'success');
    } catch (error) {
      showErrorToast('无法保存同步配置', error);
    } finally {
      setBusyAction(null);
    }
  }, [config, collectDraft, persist, closeForm]);

  const handleCancel = React.useCallback(() => {
    const current = activeProfile();
    if (current) draftsRef.current.delete(current.id);
    if (config && current?.id === pendingIdRef.current) {
      const pending = pendingIdRef.current;
      const prev = bridge.syncConfig?.activeProfileId ?? previousIdRef.current;
      const profiles = config.profiles.filter(p => p.id !== pending);
      const activeProfileId = profiles.some(p => p.id === prev) ? prev! : profiles[0]?.id ?? '';
      const next = { ...config, profiles, activeProfileId };
      setConfig(next);
      pendingIdRef.current = null;
      previousIdRef.current = null;
      setPreview(null);
      void refreshPreview(next);
    }
    closeForm();
  }, [config, activeProfile, bridge.syncConfig, closeForm, refreshPreview]);

  const deleteProfile = React.useCallback(async (id: string) => {
    if (!config) return;
    let remaining = config.profiles.filter(p => p.id !== id);
    if (!remaining.some(profile => profile.id !== pendingIdRef.current)) remaining = [...remaining, defaultProfile(newProfileId())];
    const nextActive = remaining.some(p => p.id === config.activeProfileId)
      ? config.activeProfileId
      : remaining.find(profile => profile.id !== pendingIdRef.current)!.id;
    const next = { ...config, profiles: remaining, activeProfileId: nextActive };
    if (id === pendingIdRef.current) {
      const previous = bridge.syncConfig?.activeProfileId ?? previousIdRef.current;
      if (remaining.some(profile => profile.id === previous)) next.activeProfileId = previous!;
      pendingIdRef.current = null;
      previousIdRef.current = null;
      draftsRef.current.delete(id);
      setConfig(next);
      closeForm();
      setPreview(null);
      void refreshPreview(next);
      return;
    }
    setBusyAction('delete');
    try {
      await persist(next, false);
      draftsRef.current.delete(id);
      closeForm();
      showToast('同步配置已删除', 'success');
    } catch (error) {
      showErrorToast('无法保存同步配置', error);
    } finally {
      setBusyAction(null);
    }
  }, [config, persist, closeForm, bridge.syncConfig, refreshPreview]);

  const handleRun = React.useCallback(async () => {
    if (!config || running || previewing || busyAction || choosingPath) return;
    if (!preview?.ready) return;
    let cfg = config;
    if (formOpen) {
      const draft = collectDraft();
      if (draft) cfg = { ...config, profiles: config.profiles.map(p => p.id === draft.id ? draft : p) };
    }
    const runProfileId = cfg.activeProfileId;
    if (!cfg.profiles.some(profile => profile.id === runProfileId)) return;
    previewRequestRef.current += 1;
    setPreviewing(false);
    setRunning(true);
    setExpandedEntryKey(null);
    setSbsModal(null);
    progressId.current = newProfileId();
    setRunProgress(null);
    setRunIssues([]);
    setRunErrorDetail('');
    try {
      const otherPending = cfg.profiles.filter(profile => profile.id === pendingIdRef.current && profile.id !== runProfileId);
      const saved = await bridge.api.saveSyncConfig({ ...cfg, profiles: cfg.profiles.filter(profile => !otherPending.includes(profile)) });
      setConfig({ ...saved, profiles: [...saved.profiles, ...otherPending] });
      draftsRef.current.delete(runProfileId);
      if (pendingIdRef.current === runProfileId) {
        pendingIdRef.current = null;
        previousIdRef.current = null;
      }
      bridge.patch({ syncConfig: saved });
      const result = await bridge.api.runConfigSync({
        profileId: runProfileId,
        progressId: progressId.current,
      });
      setPreview(result.preview);
      setRunIssues(result.issues);
      setRunFailed(result.status === 'failed' || result.failed > 0);
      resetDiffViewState();
      const completed = result.completed ?? result.written ?? 0;
      const forgotten = result.forgotten ?? 0;
      const synced = Math.max(0, completed - forgotten);
      const resultNote = forgotten > 0
        ? synced > 0 ? `已同步 ${synced} 项；已清理 ${forgotten} 条历史记录` : `已清理 ${forgotten} 条历史记录`
        : `已同步 ${synced} 项`;
      const warningNote = result.preview.warnings > 0 ? '；另有兼容转换说明' : '';
      showToast(
        result.status === 'failed' && result.failed === 0
          ? result.preview.message || '同步未执行，请检查配置'
          : result.failed > 0
          ? `${resultNote}；${result.failed} 项未完成`
          : `${resultNote}${warningNote}`,
        result.status === 'failed' ? 'error'
          : result.failed > 0 || result.preview.warnings > 0 ? 'info' : 'success'
      );
    } catch (error) {
      const reason = normalizeErrorMessage(error);
      setRunFailed(true);
      setRunErrorDetail(reason);
      showToast(reason ? `同步失败：${reason}` : '同步失败', 'error');
    } finally {
      setRunning(false);
    }
  }, [config, preview, formOpen, collectDraft, bridge.api, bridge.patch, running, previewing, busyAction, choosingPath, resetDiffViewState]);

  const handleQuickFixSource = React.useCallback(async (issue: FixableSourceIssue) => {
    if (!config || busyAction || running || choosingPath) return;
    const currentProfile = activeProfile();
    if (!currentProfile) return;
    const removeKey = syncPathKey(issue.sourcePath);
    const baseSources = formOpen
      ? draftSources.map(source => source.trim()).filter(Boolean)
      : currentProfile.sources;
    const remaining = baseSources.filter(source => syncPathKey(source) !== removeKey);
    const savedRemaining = currentProfile.sources.filter(source => syncPathKey(source) !== removeKey);
    const nextSources = formOpen ? remaining : savedRemaining;
    if (nextSources.length === 0) {
      setDraftSources(sourceDraftSlots([]));
      if (!formOpen) {
        openForm({ ...currentProfile, sources: [] });
      }
      showToast(
        issue.kind === 'overlap' ? '已移除重叠源目录，请重新选择源目录' : '已移除失效源目录，请重新选择源目录',
        'info'
      );
      return;
    }
    const updatedProfile: ConfigSyncProfile = {
      ...currentProfile,
      ...(formOpen ? {
        name: draftName.trim() || currentProfile.name || '未命名配置',
        target: draftTarget.trim() || currentProfile.target,
      } : {}),
      sources: nextSources,
    };
    const nextConfig: ConfigSyncProfilesConfig = {
      ...config,
      profiles: config.profiles.map(profile => profile.id === updatedProfile.id ? updatedProfile : profile),
    };
    if (formOpen) {
      setDraftSources(sourceDraftSlots(nextSources));
    }
    if (updatedProfile.id === pendingIdRef.current) {
      setConfig(nextConfig);
      void refreshPreview(nextConfig);
      showToast(issue.kind === 'overlap' ? '已移除重叠源目录' : '已移除失效源目录', 'success');
      return;
    }
    setBusyAction('save');
    try {
      await persist(nextConfig, true, updatedProfile.id);
      draftsRef.current.delete(updatedProfile.id);
      showToast(issue.kind === 'overlap' ? '已移除重叠源目录' : '已移除失效源目录', 'success');
    } catch (error) {
      showErrorToast('无法保存同步配置', error);
    } finally {
      setBusyAction(null);
    }
  }, [config, busyAction, running, choosingPath, activeProfile, formOpen, draftSources, draftName, draftTarget, openForm, refreshPreview, persist]);

  const openSyncPath = React.useCallback(async (filePath: string, label: '源文件' | '本地文件') => {
    if (!preview || openingPath) return;
    setOpeningPath(filePath);
    try {
      await bridge.api.openConfigSyncPath({ profileId: preview.profileId, filePath });
    } catch {
      showToast(`无法打开${label}`, 'error');
    } finally {
      setOpeningPath(null);
    }
  }, [preview, openingPath, bridge.api]);

  const loadEntryDiff = React.useCallback((entry: ConfigSyncPreviewEntry, entryKey: string, force = false) => {
    if (entry.kind === 'blocked' || !preview) return;
    if (!bridge.api.previewConfigSyncDiff) {
      setDiffCache(prev => prev[entryKey]?.status === 'unsupported' ? prev : { ...prev, [entryKey]: { status: 'unsupported' } });
      return;
    }
    const existing = diffCacheRef.current[entryKey];
    if (!force && (existing?.status === 'ready' || existing?.status === 'loading' || diffInFlightRef.current.has(entryKey))) {
      return;
    }
    const gen = previewGenRef.current;
    diffInFlightRef.current.add(entryKey);
    setDiffCache(prev => ({ ...prev, [entryKey]: { status: 'loading' } }));

    const currentCfg = configRef.current;
    const isPendingDraft = Boolean(currentCfg && currentCfg.activeProfileId === pendingIdRef.current);
    const payload: ConfigSyncDiffRequest = isPendingDraft && currentCfg
      ? {
          version: currentCfg.version,
          activeProfileId: currentCfg.activeProfileId,
          profiles: currentCfg.profiles,
          profileId: currentCfg.activeProfileId,
          relativePath: entry.relativePath,
          sourcePath: entry.sourcePath,
          targetPath: entry.targetPath,
          kind: entry.kind,
        }
      : {
          profileId: preview.profileId,
          relativePath: entry.relativePath,
          sourcePath: entry.sourcePath,
          targetPath: entry.targetPath,
          kind: entry.kind,
        };

    void bridge.api.previewConfigSyncDiff(payload).then(data => {
      if (gen !== previewGenRef.current) return;
      diffInFlightRef.current.delete(entryKey);
      const model = buildSyncDiff(data.targetText, data.sourceText);
      setDiffCache(prev => ({ ...prev, [entryKey]: { status: 'ready', data, model } }));
    }).catch(error => {
      if (gen !== previewGenRef.current) return;
      diffInFlightRef.current.delete(entryKey);
      const message = normalizeErrorMessage(error) || '请稍后重试';
      setDiffCache(prev => ({ ...prev, [entryKey]: { status: 'error', message } }));
    });
  }, [preview, bridge.api]);

  const togglePreviewRow = React.useCallback((entry: ConfigSyncPreviewEntry, entryKey: string) => {
    setExpandedEntryKey(current => {
      const opening = current !== entryKey;
      if (opening) {
        setMountedEntryKeys(prev => {
          if (prev.has(entryKey)) return prev;
          const next = new Set(prev);
          next.add(entryKey);
          return next;
        });
        if (entry.kind !== 'blocked') {
          loadEntryDiff(entry, entryKey);
        }
        return entryKey;
      }
      return null;
    });
  }, [loadEntryDiff]);

  const handleUnfoldDiff = React.useCallback((foldKey: string) => {
    setUnfoldedFolds(prev => {
      if (prev.has(foldKey)) return prev;
      const next = new Set(prev);
      next.add(foldKey);
      return next;
    });
  }, []);

  const add = Number(preview?.add) || 0;
  const update = Number(preview?.update) || 0;
  const remove = Number(preview?.remove) || 0;
  const adopt = Number(preview?.adopt) || 0;
  const blocked = Number(preview?.blocked) || 0;
  const resolvable = Number(preview?.resolvable) || 0;
  const skipped = Number(preview?.skipped) || 0;
  const warningDetails = preview?.warningDetails ?? [];
  const { compatibilityOutcomes, hasOtherCompatibilityAdjustments, compatibilityFiles } = React.useMemo(() => {
    const outcomeIds = [...new Set(
      warningDetails.flatMap(item => item.messages.map(compatibilityOutcome)).filter((outcome): outcome is CompatibilityOutcome => outcome !== null)
    )];
    return {
      compatibilityOutcomes: COMPATIBILITY_OUTCOME_ORDER
        .filter(outcome => outcomeIds.includes(outcome))
        .map(outcome => COMPATIBILITY_OUTCOMES[outcome]),
      hasOtherCompatibilityAdjustments: outcomeIds.includes('unsupported-settings'),
      compatibilityFiles: warningDetails
        .map(item => ({
          relativePath: item.relativePath,
          messages: item.messages.filter(message => compatibilityOutcome(message) !== null)
        }))
        .filter(item => item.messages.length > 0),
    };
  }, [warningDetails]);
  const hasSyncNotes = compatibilityOutcomes.length > 0 || hasOtherCompatibilityAdjustments || skipped > 0;
  const entries = preview?.entries ?? [];
  const filteredEntries = React.useMemo(() => {
    let actionOrder = 0;
    return entries.map((entry, index) => ({
      entry,
      index,
      actionOrder: entry.kind === 'blocked' ? -1 : actionOrder++,
    })).filter(({ entry }) => {
      const conflict = entry.kind === 'blocked';
      return (view.filter === 'all' || (view.filter === 'conflicts' ? conflict : !conflict))
        && `${entry.relativePath} ${entry.sourcePath ?? ''} ${entry.targetPath ?? ''}`.toLocaleLowerCase().includes(view.query.trim().toLocaleLowerCase());
    });
  }, [entries, view.filter, view.query]);
  const pending = add + update + adopt + remove;
  const previewTotal = pending + blocked;
  const showResolveAction = !runFailed && (resolvable > 0 || blocked > 0);
  const summaryCount = previewTotal;
  const summaryLabel = blocked > 0 ? runFailed ? '项未完成' : '项待处理' : '项待同步';
  const interactionBusy = running || busyAction !== null || choosingPath !== null;
  const runDisabled = interactionBusy || previewing || !preview?.ready || previewTotal === 0 && !runFailed;
  const runLabel = running
    ? '同步中…'
    : runFailed ? '重试同步' : pending > 0 ? '同步全部' : '同步';
  const hasRunProgress = running && runProgress && runProgress.phase !== 'planning' && runProgress.total > 0;
  const liveDrained = hasRunProgress ? Math.max(0, runProgress.completed) : 0;
  // Normal-flow lists (<=80 items) collapse cleared rows smoothly in place;
  // large virtualized lists (>80 items) slice drained items so scrolling stays at 60fps.
  const largeListMode = filteredEntries.length > 80;
  const displayEntries = React.useMemo(() => {
    if (!largeListMode || liveDrained <= 0) return filteredEntries;
    return filteredEntries.filter(item => item.actionOrder < 0 || item.actionOrder >= liveDrained);
  }, [filteredEntries, largeListMode, liveDrained]);
  const allVisibleDrained = liveDrained > 0 && filteredEntries.length > 0 && filteredEntries.every(
    item => item.actionOrder >= 0 && item.actionOrder < liveDrained
  );

  const cfg = config ?? { version: 5 as const, activeProfileId: '', profiles: [] };
  const current = activeProfile();
  const targets: ConfigSyncTargets = current?.targets ?? { claude: true, codex: true, antigravity: false, kiro: false };
  const antigravityEnabled = Boolean(targets.antigravity);
  const kiroEnabled = Boolean(targets.kiro);
  const noTargets = !!current && !targets.claude && !targets.codex && !antigravityEnabled && !kiroEnabled;
  const previewFailed = !!preview?.message && preview.message.startsWith('无法计算同步差异');
  const parentObstacles = preview?.parentObstacles ?? [];
  const previewReason = previewFailed && !noTargets
    ? (preview?.message ?? '').replace(/^无法计算同步差异[：:]?/u, '') || preview?.message
    : '';
  const fixableSource = React.useMemo(() => {
    if (!previewFailed || !current) return null;
    const candidateSources = formOpen ? [...draftSources, ...current.sources] : current.sources;
    return extractFixableSourceIssue(previewReason, candidateSources);
  }, [previewFailed, current, formOpen, draftSources, previewReason]);
  const parentObstacleSummary = React.useMemo(() => {
    if (noTargets || previewFailed || !preview?.ready || hasRunProgress || parentObstacles.length === 0) return '';
    const labels = parentObstacles.slice(0, 2).map(item => item.relativePath);
    const joined = labels.join('、') + (parentObstacles.length > 2 ? ` 等 ${parentObstacles.length} 处` : '');
    const allLinks = parentObstacles.every(item => item.isLink);
    return allLinks
      ? `检测到符号链接目录（${joined}），点击「自动处理」将先备份原链接再同步`
      : `检测到占位目录或链接（${joined}），点击「自动处理」将先备份原对象再同步`;
  }, [noTargets, previewFailed, preview?.ready, hasRunProgress, parentObstacles]);
  const runFailureSummary = !noTargets && !previewFailed && runFailed && runIssues.length === 0 ? runErrorDetail : '';
  // One summary line, one optional detail line. The count only appears when
  // there is something to do; failures are red and keep the backend reason.
  const summaryMain: React.ReactNode = hasRunProgress
    ? <><span className="mono">{runProgress.completed} / {runProgress.total}</span> 项已处理</>
    : noTargets
    ? '未选择同步目标'
    : !preview
      ? (previewing || !config ? '正在读取配置…' : '尚未比较')
      : previewFailed
        ? '无法比较'
        : preview.message && previewTotal === 0
          ? preview.message
          : previewTotal === 0
            ? '已是最新'
            : <><span className="mono" id="syncPending">{summaryCount}</span> {summaryLabel}</>;
  const summaryDetail: string | undefined = previewReason || runFailureSummary || parentObstacleSummary;
  const summaryDetailWarn = previewFailed || !!runFailureSummary;
  const syncPrimaryRecoveryAction = (() => {
    if (!summaryDetailWarn) return null;
    if (fixableSource) {
      return {
        id: 'syncQuickFixBtn',
        label: fixableSource.kind === 'overlap' ? '移除重叠来源' : '移除失效来源',
        onClick: () => void handleQuickFixSource(fixableSource),
      };
    }
    if (previewFailed && !formOpen && current) {
      return {
        id: undefined,
        label: '检查目录',
        onClick: () => openForm(current),
      };
    }
    return null;
  })();

  return (
    <section
      className={`page${active ? ' current' : ''}`}
      ref={page}
      id="page-sync"
      aria-label="同步"
      inert={active ? undefined : true}
    >
      <div className="page-inner">
        <div className="page-head"><h1>配置同步</h1></div>

        <div className="sync-head">
          <Tabs value={cfg.activeProfileId} className="sync-profile-tabs" onValueChange={id => { if (id && id !== cfg.activeProfileId) selectProfile(String(id)); }}>
            <OverflowTabs id="profileSeg" label="同步配置" items={cfg.profiles.map(p => ({ id: p.id, label: p.name }))}
              value={cfg.activeProfileId} disabled={interactionBusy}
              action={{ id: 'addProfile', label: '新增配置', iconOnly: true, onClick: addProfile }}
              onSelect={id => {
                if (id !== cfg.activeProfileId) selectProfile(id);
                else if (formOpen) void handleSave();
                else openEdit(id);
              }} />
          </Tabs>

          <Group className="sync-targets" aria-label="同步目标">
            <HoverTip content={`Claude ${targets.claude ? '已启用' : '已关闭'}`} side="top">
              <Button variant="ghost" size="icon"
                type="button"
                className="target-toggle"
                role="switch"
                data-target="claude"
                aria-checked={targets.claude}
                aria-label={`同步到 Claude，${targets.claude ? '已启用' : '已关闭'}`}
                disabled={interactionBusy}
                aria-busy={busyTarget === 'claude'}
                onClick={() => toggleTarget('claude')}
              >
                {busyTarget === 'claude'
                  ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                  : <svg className="brand-icon" viewBox="0 0 24 24" aria-hidden="true"><use href="#brand-claude" /></svg>}
              </Button>
            </HoverTip>
            <HoverTip content={`ChatGPT ${targets.codex ? '已启用' : '已关闭'}`} side="top">
              <Button variant="ghost" size="icon"
                type="button"
                className="target-toggle"
                role="switch"
                data-target="codex"
                aria-checked={targets.codex}
                aria-label={`同步到 ChatGPT，${targets.codex ? '已启用' : '已关闭'}`}
                disabled={interactionBusy}
                aria-busy={busyTarget === 'codex'}
                onClick={() => toggleTarget('codex')}
              >
                {busyTarget === 'codex'
                  ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                  : <svg className="brand-icon" viewBox="0 0 24 24" aria-hidden="true"><use href="#brand-chatgpt" /></svg>}
              </Button>
            </HoverTip>
            <HoverTip content={`Antigravity ${antigravityEnabled ? '已启用' : '已关闭'}`} side="top">
              <Button variant="ghost" size="icon"
                type="button"
                className="target-toggle"
                role="switch"
                data-target="antigravity"
                aria-checked={antigravityEnabled}
                aria-label={`同步到 Antigravity，${antigravityEnabled ? '已启用' : '已关闭'}`}
                disabled={interactionBusy}
                aria-busy={busyTarget === 'antigravity'}
                onClick={() => toggleTarget('antigravity')}
              >
                {busyTarget === 'antigravity'
                  ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                  : <svg className="brand-icon" viewBox="0 0 24 24" aria-hidden="true"><use href="#brand-antigravity" /></svg>}
              </Button>
            </HoverTip>
            <HoverTip content={`Kiro ${kiroEnabled ? '已启用' : '已关闭'}`} side="top">
              <Button variant="ghost" size="icon"
                type="button"
                className="target-toggle"
                role="switch"
                data-target="kiro"
                aria-checked={kiroEnabled}
                aria-label={`同步到 Kiro，${kiroEnabled ? '已启用' : '已关闭'}`}
                disabled={interactionBusy}
                aria-busy={busyTarget === 'kiro'}
                onClick={() => toggleTarget('kiro')}
              >
                {busyTarget === 'kiro'
                  ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                  : <svg className="brand-icon" viewBox="0 0 24 24" aria-hidden="true"><use href="#brand-kiro" /></svg>}
              </Button>
            </HoverTip>
            <SyncSettingsSheet config={config} disabled={interactionBusy} onSave={saveSettings} />
          </Group>
        </div>

        <div ref={profileFormRef} className="profile-form" id="profileForm" hidden={!formOpen} data-open={formOpen ? 'true' : 'false'}>
          <div className="field-row">
            <span className="fr-label">名称</span>
            <div className="fr-value">
              <input
                type="text"
                className={`txt-input${isWorkspaceTemplate(draftName) ? ' workspace-template' : ''}`}
                id="pfName"
                value={draftName}
                spellCheck={false}
                aria-label="配置名称"
                disabled={interactionBusy}
                onChange={e => setDraftName(e.target.value)}
              />
            </div>
          </div>
          <div className="field-row align-start">
            <span className="fr-label">源目录</span>
            <div className="fr-value block">
              <div id="srcList" ref={srcListFadeRef}>
                {draftSources.slice(0, view.sourcesExpanded ? undefined : 3).map((src, idx) => {
                  const emptyOnly = draftSources.length <= 1 && (!src.trim() || isWorkspaceTemplate(src));
                  return (
                    <div key={idx} className="src-line">
                      <SyncDirectoryPicker path={src} placeholder={SOURCE_SLOT_PLACEHOLDERS[0]}
                        data-src-choose={idx} aria-label={`源目录 ${idx + 1}，点击选择`}
                        disabled={interactionBusy} busy={choosingPath === `source-${idx}`}
                        onClick={() => chooseSource(idx)} />
                      <button type="button" className="src-rm" data-src-rm={idx}
                        aria-label="移除源目录" title={emptyOnly ? undefined : '移除源目录'}
                        disabled={interactionBusy || emptyOnly}
                        onClick={() => removeSource(idx)}>
                        <Trash2 size={14} strokeWidth={1.75} aria-hidden="true" />
                      </button>
                    </div>
                  );
                })}
              </div>
              <Group className="sync-source-actions" aria-label="源目录操作">
              <Button variant="ghost" size="sm" id="srcAdd" className="inline-add-slot" disabled={interactionBusy} aria-busy={choosingPath === 'source-add'} onClick={() => { updateView({ sourcesExpanded: true }); void addSource(); }}>
                {choosingPath === 'source-add' && <LoaderCircle className="sync-button-spinner" aria-hidden="true" />}
                <span>{choosingPath === 'source-add' ? '选择中…' : '添加源目录'}</span>
              </Button>
              {draftSources.length > 3 && <Button variant="ghost" size="sm" className="inline-add-slot sync-source-expand" aria-expanded={view.sourcesExpanded}
                onClick={() => updateView({ sourcesExpanded: !view.sourcesExpanded })}>
                <span>{view.sourcesExpanded ? '收起源目录' : '展开全部'}</span>
                <ChevronDown size={14} aria-hidden="true" className={view.sourcesExpanded ? 'source-expand-icon expanded' : 'source-expand-icon'} />
              </Button>}
              </Group>
            </div>
          </div>
          <div className="field-row">
            <span className="fr-label">目标目录</span>
            <div className="fr-value block">
              <div className="src-line src-line-single">
                <SyncDirectoryPicker id="pfDstChoose" path={draftTarget} placeholder="{workspace}/Client"
                  aria-label="目标目录，点击选择" disabled={interactionBusy}
                  busy={choosingPath === 'target'} onClick={chooseTarget} />
              </div>
            </div>
          </div>
          <div className="prov-save-bar">
            <ConfigurationDeleteAction id="profileDel" disabled={interactionBusy}
              confirmation={{ title: `删除配置「${activeProfile(config)?.name || '未命名'}」？`, body: '该配置将从列表中移除，已同步的文件不受影响。' }}
              onDelete={async () => { const profile = activeProfile(config); if (profile) await deleteProfile(profile.id); }} />
            <Button variant="outline" type="button" id="pfCancel" disabled={interactionBusy} onClick={handleCancel}>取消</Button>
            <Button variant="default"
              type="button"
              id="pfSave"
              reserveLabel="保存中…"
              disabled={interactionBusy}
              aria-busy={busyAction === 'save'}
              onClick={handleSave}
            >
              {busyAction === 'save' ? '保存中…' : '保存'}
            </Button>
          </div>
        </div>

        <div className="sync-bar" data-has-recovery={summaryDetailWarn ? 'true' : undefined}>
          <div className="sync-summary">
            <div className="sync-summary-head">
              <div className="sum-main">{summaryMain}</div>
              {hasSyncNotes && (
                <Popover.Root>
                  <Popover.Trigger
                    type="button"
                    className="configuration-close sync-notes-trigger"
                    aria-label="同步说明"
                    title="同步说明"
                  >
                    <CircleHelp size={15} aria-hidden="true" />
                  </Popover.Trigger>
                  <Popover.Portal>
                    <Popover.Positioner className="conversation-header-menu-positioner" side="bottom" align="start" sideOffset={8} collisionPadding={12}>
                      <Popover.Popup className="sync-notes-popover">
                        <div className="sync-explanation">
                          <h3>同步说明</h3>
                          {compatibilityOutcomes.length > 0 && (
                            <section className="sync-note-section">
                              <p className="sync-note-intro">文件内容会正常同步，下面这些设置会按目标客户端的能力处理：</p>
                              <ul className="sync-note-list">
                                {compatibilityOutcomes.map(outcome => (
                                  <li key={outcome.label}>
                                    <strong>{outcome.label}</strong>
                                    <span>{outcome.detail}</span>
                                  </li>
                                ))}
                              </ul>
                            </section>
                          )}
                          <div className="sync-note-foot">
                            {compatibilityFiles.length > 0 && (
                              <details className="sync-note-files">
                                <summary>查看具体文件</summary>
                                <div>
                                  {compatibilityFiles.map(item => (
                                    <div className="sync-note-file" key={item.relativePath}>
                                      <code>{item.relativePath}</code>
                                      <ul>
                                        {item.messages.map(message => <li key={message}>{message}</li>)}
                                      </ul>
                                    </div>
                                  ))}
                                </div>
                              </details>
                            )}
                            {hasOtherCompatibilityAdjustments && (
                              <p className="sync-note-scope">另有少量字段已按目标格式调整，详情见具体文件。</p>
                            )}
                            {skipped > 0 && <p className="sync-note-scope">密钥和登录信息不会同步。</p>}
                            {preview?.warningsTruncated && <p className="sync-note-scope">仅显示前 120 个文件的转换结果。</p>}
                          </div>
                        </div>
                      </Popover.Popup>
                    </Popover.Positioner>
                  </Popover.Portal>
                </Popover.Root>
              )}
            </div>
            {summaryDetail && (summaryDetailWarn ? (
              <div className="sum-detail warn sync-recovery-box" id="syncDetail" role="alert">
                <p className="provider-field-error">{summaryDetail}</p>
                <div className="sync-recovery-actions">
                  {syncPrimaryRecoveryAction && (
                    <Button
                      variant="ghost"
                      size="sm"
                      type="button"
                      id={syncPrimaryRecoveryAction.id}
                      className="provider-text-action"
                      disabled={interactionBusy}
                      onClick={syncPrimaryRecoveryAction.onClick}
                    >
                      {syncPrimaryRecoveryAction.label}
                    </Button>
                  )}
                  <Button
                    variant="ghost"
                    size="sm"
                    type="button"
                    className="provider-text-action sync-report-action"
                    disabled={interactionBusy}
                    onClick={() => openDiagnosticFeedback({
                      source: 'config-sync',
                      error: summaryDetail,
                      errorCode: previewFailed ? 'sync-preview-failed' : 'sync-run-failed',
                    })}
                  >
                    {t('反馈此问题')}
                  </Button>
                </div>
              </div>
            ) : (
              <div className="sum-detail" id="syncDetail">
                <span>{summaryDetail}</span>
              </div>
            ))}
          </div>
          <Group className="sync-actions" aria-label="同步操作">
            <RefreshButton
              busy={previewing}
              label="重新比较当前配置"
              className="sync-refresh"
              id="refreshSyncBtn"
              title="重新比较当前配置"
              disabled={interactionBusy || !config}
              onClick={handleRefresh}
            />
            <Button
              type="button"
              variant={blocked > 0 || resolvable > 0 || runFailed ? 'danger' : 'default'}
              id={showResolveAction ? 'resolveSyncBtn' : 'runSyncBtn'}
              reserveLabel={showResolveAction ? '自动处理' : '同步全部'}
              disabled={runDisabled}
              focusableWhenDisabled={running}
              aria-busy={running}
              onClick={handleRun}
            >
              <span className="label">{running ? runLabel : showResolveAction ? '自动处理' : runLabel}</span>
            </Button>
          </Group>
        </div>

        {runIssues.length > 0 && (
          <details className="preview-item sync-run-issues" open>
            <summary>本次同步有 {runIssues.length} 项未完成</summary>
            <div className="blocked-body" role="alert">
              {runIssues.map((issue, index) => (
                <p key={`${issue.relativePath}-${index}`}><code>{issue.relativePath}</code>：{issue.message}</p>
              ))}
              <div className="sync-recovery-actions">
                <Button variant="ghost" size="sm" type="button" className="provider-text-action sync-report-action"
                  disabled={interactionBusy}
                  onClick={() => openDiagnosticFeedback({
                    source: 'config-sync',
                    error: runIssues.slice(0, 3).map(issue => `${issue.relativePath}：${issue.message}`).join('；'),
                    errorCode: 'sync-run-issues',
                  })}>
                  {t('反馈此问题')}
                </Button>
              </div>
            </div>
          </details>
        )}

        <div
          id="syncPreview"
          hidden={entries.length === 0}
          data-drained={allVisibleDrained ? 'true' : undefined}
        >
          <div className="sync-preview-tools">
            <SearchInput label="搜索同步文件" placeholder="搜索文件或路径" value={view.query} onChange={event => updateView({ query: event.target.value, scroll: 0 })} />
            <SegmentedControl label="筛选同步文件" value={view.filter} onValueChange={filter => updateView({ filter, scroll: 0 })}
              options={[{ value: 'all', label: '全部' },
                { value: 'changes', label: '待更新' },
                { value: 'conflicts', label: '未完成' }]} />
            <span className="sr-only" id="previewCount" aria-live="polite">{displayEntries.length} / {entries.length}</span>
          </div>
          <div
            id="previewList"
            onKeyDown={event => {
              if (event.key === 'Escape' && expandedEntryKey && !sbsModal) {
                setExpandedEntryKey(null);
              }
            }}
          >
            {!allVisibleDrained && !displayEntries.length && <div className="list-empty" role="status">没有匹配项</div>}
            <WindowedList key={`${profileId}:${view.scrollReset}`} items={displayEntries} itemKey={({ index, entry }) => `${index}:${entry.kind}:${entry.relativePath}`}
              label="同步文件" scrollTop={listScrollTop} onScrollChange={handleListScroll}
              renderItem={({ entry, index, actionOrder }) => {
              const cleared = !largeListMode && actionOrder >= 0 && actionOrder < liveDrained;
              const entryKey = `${index}:${entry.kind}:${entry.relativePath}`;
              const expanded = !running && expandedEntryKey === entryKey;
              const mounted = expanded || mountedEntryKeys.has(entryKey);
              const panelId = `sync-diff-panel-${index}`;
              const detail = entry.detail || '该项暂未同步，其他内容不受影响。';
              const kindLabel = entry.kind === 'add'
                ? '新增'
                : entry.kind === 'adopt'
                  ? '纳入'
                  : entry.kind === 'remove'
                    ? '删除'
                    : entry.kind === 'update'
                      ? '更新'
                      : entry.resolvable
                          ? '可解决'
                          : '未完成';
              const kindClass = entry.kind === 'add'
                ? 'add'
                : entry.kind === 'adopt'
                  ? 'adopt'
                  : entry.kind === 'remove'
                    ? 'del'
                    : entry.kind === 'blocked'
                        ? 'blocked'
                        : 'upd';
              const row = (
                <>
                  <span className={`pv-kind ${kindClass}`}>{kindLabel}</span>
                  <code className="pv-path" title={[entry.relativePath, entry.detail, ...(entry.warnings || [])].filter(Boolean).join('\n')}>{entry.relativePath}</code>
                  <span className="pv-chevron" aria-hidden="true"><ChevronRight className="disclosure-chevron" /></span>
                </>
              );
              return (
                <div
                  key={`${entry.kind}-${entry.relativePath}-${index}`}
                  className={cleared ? 'preview-item sync-row-cleared' : 'preview-item'}
                  data-expanded={expanded ? 'true' : 'false'}
                  aria-hidden={cleared || undefined}
                >
                  <div className="sync-row-clip">
                    <button
                      type="button"
                      className="preview-row expandable"
                      aria-expanded={expanded}
                      aria-controls={panelId}
                      disabled={interactionBusy}
                      onClick={() => togglePreviewRow(entry, entryKey)}
                    >
                      {row}
                    </button>
                    <div
                      className="inline-diff-collapse"
                      id={panelId}
                      data-open={expanded ? 'true' : 'false'}
                      aria-hidden={!expanded || undefined}
                      inert={expanded ? undefined : true}
                    >
                      <div className="inline-diff-inner">
                        {mounted && (
                          entry.kind === 'blocked' ? (
                            <div className="inline-diff-well">
                              <SyncBlockedDetail
                                entry={entry}
                                detail={detail}
                                openingPath={openingPath}
                                disabled={interactionBusy}
                                onOpen={(path, label) => void openSyncPath(path, label)}
                              />
                            </div>
                          ) : (
                            <SyncInlineDiffPanel
                              entry={entry}
                              entryKey={entryKey}
                              loadState={diffCache[entryKey]}
                              unfoldedFolds={unfoldedFolds}
                              openingPath={openingPath}
                              disabled={interactionBusy}
                              onUnfold={handleUnfoldDiff}
                              onRetry={() => loadEntryDiff(entry, entryKey, true)}
                              onOpenSbs={() => setSbsModal({ entryKey, entry, kindLabel, kindClass })}
                              onOpenFile={(path, label) => void openSyncPath(path, label)}
                            />
                          )
                        )}
                      </div>
                    </div>
                  </div>
                </div>
              );
            }} />
            {preview?.truncated && (
              <div className="preview-item">
                <div className="preview-row empty">
                  <span className="pv-note">仅显示前 120 项，执行时会处理全部差异</span>
                </div>
              </div>
            )}
          </div>
        </div>

        {(() => {
          const modalState = sbsModal ? diffCache[sbsModal.entryKey] : undefined;
          const modalReady = modalState?.status === 'ready' ? modalState : null;
          return (
            <SyncSideBySideDialog
              open={Boolean(sbsModal && modalReady && !running)}
              entry={sbsModal?.entry ?? null}
              entryKey={sbsModal?.entryKey ?? ''}
              kindLabel={sbsModal?.kindLabel ?? ''}
              kindClass={sbsModal?.kindClass ?? ''}
              diffData={modalReady?.data ?? null}
              model={modalReady?.model ?? null}
              unfoldedFolds={unfoldedFolds}
              openingPath={openingPath}
              disabled={interactionBusy}
              onOpenChange={open => { if (!open) setSbsModal(null); }}
              onUnfold={handleUnfoldDiff}
              onOpenFile={(path, label) => void openSyncPath(path, label)}
            />
          );
        })()}

        <svg width="0" height="0" aria-hidden="true" style={{ position: 'absolute' }}>
          <defs>
            <path id="brand-claude" d={CLAUDE_MARK} />
            <path id="brand-chatgpt" d={CHATGPT_MARK} />
            <path id="brand-antigravity" d={ANTIGRAVITY_MARK} />
            <path id="brand-kiro" fillRule="evenodd" d={KIRO_MARK} />
          </defs>
        </svg>
      </div>
    </section>
  );
}
