import * as React from 'react';
import { ArrowUpRight, Check, CircleAlert, CircleHelp, ChevronDown, ChevronRight, FileText, Plus, Trash2, LoaderCircle } from 'lucide-react';
import { Popover } from '@base-ui/react/popover';
import type {
  ConfigSyncProfile,
  ConfigSyncProfilesConfig,
  ConfigSyncPreview,
  ConfigSyncPreviewEntry,
  ConfigSyncIssue,
  ConfigSyncTargets,
  ConfigSyncWorkspaceSuggestion
} from '@/bridge/types';
import { useBridge } from '@/bridge/store';
import { showToast, showErrorToast } from '@/lib/toast';
import { useConfirm } from '@/components/ui/confirm-dialog';
import { ConfigurationDeleteAction } from '@/components/ui/configuration-delete-action';
import { t } from '@/lib/i18n';
import { Tabs } from '@/components/ui/tabs';
import { Button } from '@/components/ui/button';
import { Group } from '@/components/ui/group';
import { SearchInput } from '@/components/ui/search-input';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { RefreshButton } from '@/components/ui/refresh-button';
import { DirectoryPicker } from '@/components/ui/directory-picker';
import { Progress } from '@/components/ui/progress';
import type { ConfigSyncProgress } from '@/bridge/types';
import { OverflowTabs } from '@/components/ui/overflow-tabs';
import { WindowedList } from '@/components/ui/windowed-list';
import { usePageScroll } from '@/lib/usePageScroll';
import { normalizeErrorMessage } from '../../../shared/errors';
import { SyncSettingsSheet, type SyncSettingsPatch } from './SyncSettingsSheet';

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
    case 'write-failed':
    case 'remove-failed':
      return 'local';
    default:
      return null;
  }
}

function SyncFileOption({ label, path, problem, opening, disabled, onOpen, children }: {
  label: '源文件' | '本地文件';
  path: string;
  problem?: string;
  opening: boolean;
  disabled: boolean;
  onOpen: (path: string) => void;
  children?: React.ReactNode;
}): React.ReactElement {
  return <div className="sync-file-option" role="group" aria-label={label} data-problem={problem ? 'true' : undefined}>
    <Button variant="ghost" type="button" className="sync-file-link"
      aria-label={`打开${label}`} title={`打开${label}\n${path}`} disabled={disabled}
      aria-busy={opening} onClick={() => onOpen(path)}>
      <FileText className="sync-file-icon" aria-hidden="true" />
      <span className="sync-file-caption">{label}</span>
      <code className="sync-file-path">{path}</code>
      {opening ? <LoaderCircle className="sync-file-open sync-button-spinner" aria-hidden="true" />
        : <ArrowUpRight className="sync-file-open" aria-hidden="true" />}
    </Button>
    {problem && <p className="sync-file-problem">{problem}</p>}
    {children}
  </div>;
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
    title={configured ? path : t('选择目录以查找配置来源和目标')}
  />;
}

// Brand marks for the sync-target toggles (filled paths, colored via currentColor).
const CLAUDE_MARK = 'm4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z';
const CHATGPT_MARK = 'M22.282 9.821a6 6 0 0 0-.516-4.91 6.05 6.05 0 0 0-6.51-2.9A6.065 6.065 0 0 0 4.981 4.18a6 6 0 0 0-3.998 2.9 6.05 6.05 0 0 0 .743 7.097 5.98 5.98 0 0 0 .51 4.911 6.05 6.05 0 0 0 6.515 2.9A6 6 0 0 0 13.26 24a6.06 6.06 0 0 0 5.772-4.206 6 6 0 0 0 3.997-2.9 6.06 6.06 0 0 0-.747-7.073M13.26 22.43a4.48 4.48 0 0 1-2.876-1.04l.141-.081 4.779-2.758a.8.8 0 0 0 .392-.681v-6.737l2.02 1.168a.07.07 0 0 1 .038.052v5.583a4.504 4.504 0 0 1-4.494 4.494M3.6 18.304a4.47 4.47 0 0 1-.535-3.014l.142.085 4.783 2.759a.77.77 0 0 0 .78 0l5.843-3.369v2.332a.08.08 0 0 1-.033.062L9.74 19.95a4.5 4.5 0 0 1-6.14-1.646M2.34 7.896a4.5 4.5 0 0 1 2.366-1.973V11.6a.77.77 0 0 0 .388.677l5.815 3.354-2.02 1.168a.08.08 0 0 1-.071 0l-4.83-2.786A4.504 4.504 0 0 1 2.34 7.872zm16.597 3.855-5.833-3.387L15.119 7.2a.08.08 0 0 1 .071 0l4.83 2.791a4.494 4.494 0 0 1-.676 8.105v-5.678a.79.79 0 0 0-.407-.667m2.01-3.023-.141-.085-4.774-2.782a.78.78 0 0 0-.785 0L9.409 9.23V6.897a.07.07 0 0 1 .028-.061l4.83-2.787a4.5 4.5 0 0 1 6.68 4.66zm-12.64 4.135-2.02-1.164a.08.08 0 0 1-.038-.057V6.075a4.5 4.5 0 0 1 7.375-3.453l-.142.08L8.704 5.46a.8.8 0 0 0-.393.681zm1.097-2.365 2.602-1.5 2.607 1.5v2.999l-2.597 1.5-2.607-1.5Z';
const ANTIGRAVITY_MARK = 'M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z';

function newProfileId(): string {
  return `profile-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

function defaultProfile(id: string): ConfigSyncProfile {
  return { id, name: DEFAULT_PROFILE_NAME, sources: [...DEFAULT_SOURCES], target: DEFAULT_TARGET, targets: { claude: true, codex: true, antigravity: false } };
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

function applyWorkspaceSuggestion(
  currentSources: readonly string[],
  selectedPath: string,
  suggestion: ConfigSyncWorkspaceSuggestion | undefined,
  selectedSourceIndex?: number
): string[] {
  const next = sourceDraftSlots(currentSources);
  const discovered = [suggestion?.primarySource]
    .filter((source): source is string => !!source);
  const pathKey = (value: string) => {
    const normalized = value.trim().replace(/\\/g, '/').replace(/\/+$/, '');
    return /^(?:[a-z]:|\/\/)/i.test(normalized) ? normalized.toLowerCase() : normalized;
  };
  if (selectedSourceIndex !== undefined) {
    next[selectedSourceIndex] = discovered.some(source => pathKey(source) === pathKey(selectedPath))
      ? selectedPath : suggestion?.primarySource || selectedPath;
  }
  const seen = new Set<string>();
  return sourceDraftSlots([...next, ...discovered].filter(source => {
    const key = pathKey(source);
    if (!key || seen.has(key)) return false;
    seen.add(key);
    return true;
  }));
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
    /未复制|未生成|未反向映射|未(?:自动|结构化)?转换|已省略|已忽略|无等价字段|没有.*等价字段/u.test(message)
    || /无法安全映射|无法.*执行|不会执行|未按名称调用|未用于修改/u.test(message)
  ) {
    return 'unsupported-settings';
  }
  return null;
}

export function SyncPage({ active }: Props): React.ReactElement {
  const bridge = useBridge();
  const confirm = useConfirm();
  const [config, setConfig] = React.useState<ConfigSyncProfilesConfig | null>(bridge.syncConfig);
  const [preview, setPreview] = React.useState<ConfigSyncPreview | null>(null);
  const page = React.useRef<HTMLElement>(null);
  const profileId = config?.activeProfileId ?? '';
  usePageScroll(page, profileId, active);
  const [views, setViews] = React.useState<Record<string, { query: string; filter: string; sourcesExpanded: boolean; scroll: number }>>({});
  const view = views[profileId] ?? { query: '', filter: 'all', sourcesExpanded: false, scroll: 0 };
  const updateView = (patch: Partial<typeof view>) => setViews(current => ({ ...current, [profileId]: { ...(current[profileId] ?? view), ...patch } }));
  const [runIssues, setRunIssues] = React.useState<readonly ConfigSyncIssue[]>([]);
  const [runFailed, setRunFailed] = React.useState(false);
  const [formOpen, setFormOpen] = React.useState(false);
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
        if (!cancelled && progress?.progressId === progressId.current) setRunProgress(progress);
      } catch { /* The running request remains authoritative if progress is unavailable. */ }
      if (!cancelled) timer = setTimeout(read, 250);
    };
    void read();
    return () => { cancelled = true; clearTimeout(timer); };
  }, [running, bridge.api]);
  const [previewing, setPreviewing] = React.useState(false);
  const [openingPath, setOpeningPath] = React.useState<string | null>(null);
  const [choosingPath, setChoosingPath] = React.useState<string | null>(null);
  const [expandedBlockedId, setExpandedBlockedId] = React.useState<string | null>(null);
  const initialPreviewStartedRef = React.useRef(false);
  const previewRequestRef = React.useRef(0);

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
    setPreviewing(true);
    try {
      const nextPreview = await bridge.api.previewConfigSync(cfg.activeProfileId === pendingIdRef.current ? cfg : {profileId:cfg.activeProfileId});
      if (requestId !== previewRequestRef.current) return false;
      setPreview(nextPreview);
      setExpandedBlockedId(null);
      return true;
    } catch (error) {
      if (requestId !== previewRequestRef.current) return false;
      const message = previewFailureMessage(error);
      setPreview({
        profileId: cfg.activeProfileId, add: 0, update: 0, remove: 0, adopt: 0,
        unchanged: 0, skipped: 0, blocked: 0, conflicts: 0, resolvable: 0, warnings: 0, entries: [], truncated: false,
        ready: false, message,
      });
      if (notifyFailure) showToast(message, 'error');
      return false;
    } finally {
      if (requestId === previewRequestRef.current) setPreviewing(false);
    }
  }, [bridge.api]);

  // Manual refresh: always re-compares the currently displayed profile.
  const handleRefresh = React.useCallback(() => {
    if (!config || running || busyAction || choosingPath) return;
    void refreshPreview(config);
  }, [config, running, busyAction, choosingPath, refreshPreview]);

  // Compute one initial preview at startup. Returning to this page or
  // refocusing the window keeps the existing preview; the user can refresh it
  // manually, while profile/config changes refresh explicitly below.
  React.useEffect(() => {
    if (!active || !config || initialPreviewStartedRef.current) return;
    initialPreviewStartedRef.current = true;
    void refreshPreview(config, false);
  }, [active, config, refreshPreview]);

  const openForm = React.useCallback((profile: ConfigSyncProfile) => {
    guidedProfileIdsRef.current.add(profile.id);
    const draft = draftsRef.current.get(profile.id);
    setDraftName(draft?.name ?? profile.name ?? '');
    setDraftSources(sourceDraftSlots(draft?.sources ?? profile.sources));
    setDraftTarget(draft?.target ?? profile.target ?? '');
    setFormOpen(true);
  }, []);

  const closeForm = React.useCallback(() => setFormOpen(false), []);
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
    setExpandedBlockedId(null);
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
  }, [config, rememberDraft, openForm, bridge.api, bridge.patch, refreshPreview]);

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
      setRunIssues(result.issues);
      setRunFailed(result.status === 'failed' || result.failed > 0);
    }
    if (result.failed > 0 || result.status === 'failed') {
      showToast(`${name} 自动同步有 ${result.failed} 项未完成`, 'error', `sync-auto:${event.profileId}`);
    } else if (result.completed > 0) {
      showToast(`${name} 已自动同步 ${result.completed} 项`, 'success', `sync-auto:${event.profileId}`);
    }
  }), [bridge.api]);
  // Toggle a sync target (Claude / ChatGPT / Antigravity) for the active profile and persist.
  // The state lives on the profile, so switching profiles swaps the toggles too.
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
    progressId.current = newProfileId();
    setRunProgress(null);
    setRunIssues([]);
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
      setExpandedBlockedId(null);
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
      const reason = error instanceof Error && error.message ? error.message.split(/\r?\n/, 1)[0] : '';
      setRunFailed(true);
      showToast(reason ? `同步失败：${reason}` : '同步失败', 'error');
    } finally {
      setRunning(false);
    }
  }, [config, preview, formOpen, collectDraft, bridge.api, bridge.patch, running, previewing, busyAction, choosingPath]);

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

  const add = Number(preview?.add) || 0;
  const update = Number(preview?.update) || 0;
  const remove = Number(preview?.remove) || 0;
  const adopt = Number(preview?.adopt) || 0;
  const blocked = Number(preview?.blocked) || 0;
  const resolvable = Number(preview?.resolvable) || 0;
  const skipped = Number(preview?.skipped) || 0;
  const warningDetails = preview?.warningDetails ?? [];
  const compatibilityOutcomeIds = [...new Set(
    warningDetails.flatMap(item => item.messages.map(compatibilityOutcome)).filter((outcome): outcome is CompatibilityOutcome => outcome !== null)
  )];
  const compatibilityOutcomes = COMPATIBILITY_OUTCOME_ORDER
    .filter(outcome => compatibilityOutcomeIds.includes(outcome))
    .map(outcome => COMPATIBILITY_OUTCOMES[outcome]);
  const hasOtherCompatibilityAdjustments = compatibilityOutcomeIds.includes('unsupported-settings');
  const compatibilityFiles = warningDetails
    .map(item => ({
      relativePath: item.relativePath,
      messages: item.messages.filter(message => compatibilityOutcome(message) !== null)
    }))
    .filter(item => item.messages.length > 0);
  const hasSyncNotes = compatibilityOutcomes.length > 0 || hasOtherCompatibilityAdjustments || skipped > 0;
  const entries = preview?.entries ?? [];
  const filteredEntries = React.useMemo(() => entries.map((entry, index) => ({ entry, index })).filter(({ entry }) => {
    const conflict = entry.kind === 'blocked';
    return (view.filter === 'all' || (view.filter === 'conflicts' ? conflict : !conflict))
      && `${entry.relativePath} ${entry.sourcePath ?? ''} ${entry.targetPath ?? ''}`.toLocaleLowerCase().includes(view.query.trim().toLocaleLowerCase());
  }), [entries, view.filter, view.query]);
  const pending = add + update + adopt + remove;
  const previewTotal = pending + blocked;
  const showResolveAction = !runFailed && (resolvable > 0 || blocked > 0);
  const summaryCount = previewTotal;
  const summaryLabel = blocked > 0 ? runFailed ? '项未完成' : '项待处理' : '项待同步';
  const interactionBusy = running || busyAction !== null || choosingPath !== null;
  const runDisabled = interactionBusy || previewing || !preview?.ready || previewTotal === 0 && !runFailed;
  const runLabel = running
    ? runProgress?.phase === 'writing' ? '同步中…'
      : runProgress?.phase === 'checking' || runProgress?.phase === 'done' ? '正在复查…' : '正在准备…'
    : runFailed ? '重试同步' : pending > 0 ? '同步全部' : '同步';
  const hasRunProgress = running && runProgress && runProgress.phase !== 'planning' && runProgress.total > 0;

  const cfg = config ?? { version: 5 as const, activeProfileId: '', profiles: [] };
  const current = activeProfile();
  const targets: ConfigSyncTargets = current?.targets ?? { claude: true, codex: true, antigravity: false };
  const antigravityEnabled = Boolean(targets.antigravity);
  const noTargets = !!current && !targets.claude && !targets.codex && !antigravityEnabled;
  const previewFailed = !!preview?.message && preview.message.startsWith('无法计算同步差异');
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
  const summaryDetail: string | undefined = previewFailed && !noTargets
    ? (preview?.message ?? '').replace(/^无法计算同步差异[：:]?/u, '') || preview?.message
    : '';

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
            <Button variant="ghost" size="icon"
              type="button"
              className="target-toggle"
              role="switch"
              data-target="claude"
              aria-checked={targets.claude}
              aria-label={`同步到 Claude，${targets.claude ? '已启用' : '已关闭'}`}
              title={`Claude ${targets.claude ? '已启用' : '已关闭'}`}
              disabled={interactionBusy}
              aria-busy={busyTarget === 'claude'}
              onClick={() => toggleTarget('claude')}
            >
              {busyTarget === 'claude'
                ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                : <svg className="brand-icon" viewBox="0 0 24 24" aria-hidden="true"><use href="#brand-claude" /></svg>}
            </Button>
            <Button variant="ghost" size="icon"
              type="button"
              className="target-toggle"
              role="switch"
              data-target="codex"
              aria-checked={targets.codex}
              aria-label={`同步到 ChatGPT，${targets.codex ? '已启用' : '已关闭'}`}
              title={`ChatGPT ${targets.codex ? '已启用' : '已关闭'}`}
              disabled={interactionBusy}
              aria-busy={busyTarget === 'codex'}
              onClick={() => toggleTarget('codex')}
            >
              {busyTarget === 'codex'
                ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                : <svg className="brand-icon" viewBox="0 0 24 24" aria-hidden="true"><use href="#brand-chatgpt" /></svg>}
            </Button>
            <Button variant="ghost" size="icon"
              type="button"
              className="target-toggle"
              role="switch"
              data-target="antigravity"
              aria-checked={antigravityEnabled}
              aria-label={`同步到 Antigravity，${antigravityEnabled ? '已启用' : '已关闭'}`}
              title={`Antigravity ${antigravityEnabled ? '已启用' : '已关闭'}`}
              disabled={interactionBusy}
              aria-busy={busyTarget === 'antigravity'}
              onClick={() => toggleTarget('antigravity')}
            >
              {busyTarget === 'antigravity'
                ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                : <svg className="brand-icon" viewBox="0 0 24 24" aria-hidden="true"><use href="#brand-antigravity" /></svg>}
            </Button>
            <SyncSettingsSheet config={config} disabled={interactionBusy} onSave={saveSettings} />
          </Group>
        </div>

        <div className="profile-form" id="profileForm" hidden={!formOpen} data-open={formOpen ? 'true' : 'false'}>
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
              <div id="srcList">
                {draftSources.slice(0, view.sourcesExpanded ? undefined : 3).map((src, idx) => (
                  <div key={idx} className="src-line">
                    <SyncDirectoryPicker path={src} placeholder={SOURCE_SLOT_PLACEHOLDERS[0]}
                      data-src-choose={idx} aria-label={`源目录 ${idx + 1}，点击选择`}
                      disabled={interactionBusy} busy={choosingPath === `source-${idx}`}
                      onClick={() => chooseSource(idx)} />
                    <button type="button" className="src-rm" data-src-rm={idx}
                      aria-label="移除源目录" title="移除源目录" disabled={interactionBusy}
                      onClick={() => removeSource(idx)}>
                      <Trash2 size={16} strokeWidth={1.55} aria-hidden="true" />
                    </button>
                  </div>
                ))}
              </div>
              <Group className="sync-source-actions" aria-label="源目录操作">
              {draftSources.length > 3 && <Button variant="ghost" size="sm" aria-expanded={view.sourcesExpanded}
                onClick={() => updateView({ sourcesExpanded: !view.sourcesExpanded })}>
                <ChevronDown size={14} aria-hidden="true" className={view.sourcesExpanded ? 'source-expand-icon expanded' : 'source-expand-icon'} />
                <span>{view.sourcesExpanded ? '收起源目录' : '展开全部'}</span>
              </Button>}
              <Button variant="ghost" size="sm" id="srcAdd" disabled={interactionBusy} aria-busy={choosingPath === 'source-add'} onClick={() => { updateView({ sourcesExpanded: true }); void addSource(); }}>
                {choosingPath === 'source-add'
                  ? <LoaderCircle className="sync-button-spinner" aria-hidden="true" />
                  : <Plus size={14} aria-hidden="true" />}
                <span>{choosingPath === 'source-add' ? '选择中…' : '添加源目录'}</span>
              </Button>
              </Group>
            </div>
          </div>
          <div className="field-row">
            <span className="fr-label">目标目录</span>
            <div className="fr-value block">
              <div className="src-line src-line-single">
                <SyncDirectoryPicker id="pfDstChoose" path={draftTarget} placeholder="{workspace}"
                  aria-label="目标目录，点击选择" disabled={interactionBusy}
                  busy={choosingPath === 'target'} onClick={chooseTarget} />
              </div>
            </div>
          </div>
          <div className="prov-save-bar">
            <ConfigurationDeleteAction id="profileDel" disabled={interactionBusy}
              confirmation={{ title: `删除配置「${activeProfile(config)?.name || '未命名'}」？`, body: '该配置将从列表中移除，已同步的文件不受影响。' }}
              onDelete={async () => { const profile = activeProfile(config); if (profile) await deleteProfile(profile.id); }} />
            <Button variant="ghost" size="sm" type="button" className="provider-text-action" id="pfCancel" disabled={interactionBusy} onClick={handleCancel}>取消</Button>
            <Button variant="default"
              type="button"
              id="pfSave"
              disabled={interactionBusy}
              aria-busy={busyAction === 'save'}
              onClick={handleSave}
            >
              {busyAction === 'save' ? '保存中…' : '保存'}
            </Button>
          </div>
        </div>

        <div className="sync-bar">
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
            {summaryDetail && <div className={`sum-detail${previewFailed ? ' warn' : ''}`} id="syncDetail">
              <span>{summaryDetail}</span>
              {!formOpen && current && <Button variant="ghost" size="sm" type="button"
                disabled={interactionBusy} onClick={() => openForm(current)}>检查目录</Button>}
            </div>}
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
              disabled={runDisabled}
              focusableWhenDisabled={running}
              aria-busy={running}
              onClick={handleRun}
            >
              <span className="label">{running ? runLabel : showResolveAction ? '自动处理' : runLabel}</span>
            </Button>
          </Group>
          {running && <Progress className="sync-progress" aria-label="同步进度"
            value={hasRunProgress ? runProgress.completed / runProgress.total * 100 : null} />}
        </div>

        {runIssues.length > 0 && (
          <details className="preview-item sync-run-issues" open>
            <summary>本次同步有 {runIssues.length} 项未完成</summary>
            <div className="blocked-body" role="alert">
              {runIssues.map((issue, index) => (
                <p key={`${issue.relativePath}-${index}`}><code>{issue.relativePath}</code>：{issue.message}</p>
              ))}
            </div>
          </details>
        )}

        <div id="syncPreview" hidden={entries.length === 0}>
          <div className="sync-preview-tools">
            <SearchInput label="搜索同步文件" placeholder="搜索文件或路径" value={view.query} onChange={event => updateView({ query: event.target.value, scroll: 0 })} />
            <SegmentedControl label="筛选同步文件" value={view.filter} onValueChange={filter => updateView({ filter, scroll: 0 })}
              options={[{ value: 'all', label: '全部', count: view.query ? filteredEntries.length : undefined },
                { value: 'changes', label: '待更新', count: filteredEntries.length },
                { value: 'conflicts', label: '未完成', count: filteredEntries.length }]} />
            <span className="sr-only" id="previewCount" aria-live="polite">{filteredEntries.length} / {entries.length}</span>
          </div>
          <div id="previewList">
            {!filteredEntries.length && <div className="list-empty" role="status">没有匹配项</div>}
            <WindowedList key={profileId} items={filteredEntries} itemKey={({ index, entry }) => `${index}:${entry.kind}:${entry.relativePath}`}
              label="同步文件" scrollTop={view.scroll} onScrollChange={scroll => updateView({ scroll })}
              renderItem={({ entry, index }) => {
              const expandable = entry.kind === 'blocked';
              const fileProgress = running && entry.targetPath ? runProgress?.entries?.[entry.targetPath] : undefined;
              const progressLabel = fileProgress === 'processing' ? '处理中'
                  : fileProgress === 'processed' ? '已处理'
                    : fileProgress === 'failed' ? '未完成' : undefined;
              const blockedKey = `blocked-${index}`;
              const expanded = expandable && expandedBlockedId === blockedKey;
              const sourcePath = entry.sourcePath;
              const problemSide = syncProblemSide(entry);
              const detail = entry.detail || '该项暂未同步，其他内容不受影响。';
              const showGeneralDetail = !sourcePath && !entry.targetPath || entry.kind === 'blocked' && !problemSide;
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
                  <span className={`pv-kind ${kindClass}`}>{progressLabel ?? kindLabel}</span>
                  <code className="pv-path" title={[entry.relativePath, entry.detail, ...(entry.warnings || [])].filter(Boolean).join('\n')}>{entry.relativePath}</code>
                  <span className="pv-chevron" aria-hidden="true">{fileProgress === 'processing'
                    ? <LoaderCircle className="sync-button-spinner" />
                    : fileProgress === 'processed' ? <Check />
                      : fileProgress === 'failed' ? <CircleAlert />
                        : expandable ? <ChevronRight className="disclosure-chevron" /> : null}</span>
                </>
              );
              return (
                <div key={`${entry.kind}-${entry.relativePath}-${index}`} className="preview-item" data-sync-state={fileProgress}>
                  {expandable ? (
                    <button
                      type="button"
                      className="preview-row expandable"
                      aria-expanded={expanded}
                      aria-controls={`blocked-${blockedKey}`}
                      disabled={interactionBusy}
                      onClick={() => setExpandedBlockedId(current => current === blockedKey ? null : blockedKey)}
                    >
                      {row}
                    </button>
                  ) : (
                    <div className="preview-row">{row}</div>
                  )}
                  {expandable && (
                    <div className="blocked-body" id={`blocked-${blockedKey}`} hidden={!expanded}>
                      {showGeneralDetail && <p>{detail}</p>}
                      {(sourcePath || entry.targetPath) && (
                        <div className="sync-file-options" data-single={!sourcePath || !entry.targetPath ? 'true' : undefined}>
                          {sourcePath &&
                            <SyncFileOption label="源文件" path={sourcePath} problem={problemSide === 'source' ? detail : undefined}
                              opening={openingPath === sourcePath}
                              disabled={interactionBusy} onOpen={path => void openSyncPath(path, '源文件')}>
                            </SyncFileOption>}
                          {entry.targetPath &&
                            <SyncFileOption label="本地文件" path={entry.targetPath} problem={problemSide === 'local' ? detail : undefined}
                              opening={openingPath === entry.targetPath}
                              disabled={interactionBusy} onOpen={path => void openSyncPath(path, '本地文件')}>
                            </SyncFileOption>}
                        </div>
                      )}
                    </div>
                  )}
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

        <svg width="0" height="0" aria-hidden="true" style={{ position: 'absolute' }}>
          <defs>
            <path id="brand-claude" d={CLAUDE_MARK} />
            <path id="brand-chatgpt" d={CHATGPT_MARK} />
            <path id="brand-antigravity" d={ANTIGRAVITY_MARK} />
          </defs>
        </svg>
      </div>
    </section>
  );
}
