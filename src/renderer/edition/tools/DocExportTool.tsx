import * as React from 'react';
import { Menu } from '@base-ui/react/menu';
import { ChevronLeft, Ellipsis, FileUp, Folder, LoaderCircle, Plus, Settings2 } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { ChoiceSelect, type ChoiceFooterAction, type ChoiceItem } from '@/components/ui/choice-select';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import { SecretInput } from '@/components/ui/secret-input';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsList, TabsTab } from '@/components/ui/tabs';
import type { ExcelMarkdownFileResult, ModelCatalogEntry } from '@/bridge/types';
import { useBridge } from '@/bridge/store';
import { isDesktop } from '@/bridge/api';
import { openConfiguration, showToast } from '@/lib/toast';
import { useDisclosureMotion } from '@/lib/motion';
import { selectableModelIds } from '@/features/models/ModelPicker';
import { groupSubscriptionConnections, subscriptionPlatformForAccount, subscriptionServiceNames } from '@/lib/subscriptionServices';
import type { ProviderSnapshot } from '../../../shared/providers';
import { supportsProviderClient } from '../../../shared/providers';
import { normalizeErrorMessage } from '../../../shared/errors';
import { modelCatalogFailureMessage } from '../../../shared/modelCatalogError';
import { isNonConversationalModel, isUnavailableModel } from '../../../shared/modelAvailability';
import type { FeishuAuthStatus, FeishuExportConfig } from '../types';
import {
  copyTextToClipboard,
  FEISHU_PASTE_EVENT,
  FeishuExportPanel,
  isFeishuSourceText,
  type FeishuPastePayload,
  type FeishuVlmScope,
} from './FeishuExportTool';

const COPY_FLASH_MS = 1500;
const FEISHU_PASTE_TTL_MS = 15_000;

interface PendingFeishuWindow extends Window {
  __xwxPendingFeishuPaste?: FeishuPastePayload;
}

export type DocExportBusyStatus = 'excel' | 'feishu' | null;

export interface DocExportToolProps {
  readonly active: boolean;
  readonly expanded: boolean;
  readonly setExpanded: (open: boolean) => void;
  readonly allowDrop?: boolean;
  readonly onBusyChange?: (status: DocExportBusyStatus) => void;
}

type FileStatus = 'waiting' | 'running' | 'ok' | 'warn' | 'error';
type DocSourceMode = 'excel' | 'feishu';
type PreviewLabScenario = 'normal' | 'first-run' | 'download-fail' | 'auth-fail' | 'model-error' | 'partial-warn';

const DEFAULT_FEISHU_CONFIG: FeishuExportConfig = {
  version: 3,
  appId: '',
  appSecret: '',
  outputDir: '',
  maxDepth: 3,
  includeWikiChildren: true,
  compactSheet: true,
  compactWhiteboard: true,
  vlmMode: 'none',
};

const FEISHU_EXTERNAL_DEPTH_CHOICES: readonly ChoiceItem[] = [
  { id: '0', label: '不导出' },
  { id: '1', label: '最多 1 层' },
  { id: '2', label: '最多 2 层' },
  { id: '3', label: '最多 3 层' },
  { id: '-1', label: '不限层数' },
];

const NO_VLM_PROVIDER_ID = '__none__';

const PREVIEW_LAB_SCENARIOS: readonly { readonly id: PreviewLabScenario; readonly label: string; readonly note: string }[] = [
  { id: 'auth-fail', label: '授权失败', note: '模拟浏览器飞书授权超时或取消' },
  { id: 'model-error', label: '模型拉取失败', note: '模拟模型服务目录拉取失败与重试恢复' },
  { id: 'partial-warn', label: '部分提醒', note: '模拟无权限子文档、直读回退与单图识图失败' },
  { id: 'normal', label: '正常导出', note: '模拟流式进度与导出后的 Markdown 预览' },
];

const SAMPLE_FEISHU_LINK = 'https://example.feishu.cn/wiki/DemoWiki001，https://example.feishu.cn/sheets/DemoSheet001、https://example.feishu.cn/docx/DemoDocx002';

interface ExcelFileRow {
  path: string;
  name: string;
  status: FileStatus;
  detail: string;
  outputPath: string;
}

function fileName(p: string): string {
  return String(p || '').split(/[\\/]/).pop() || String(p || '');
}

function conversionError(error: unknown, fallback = '转换失败'): string {
  return normalizeErrorMessage(error) || fallback;
}

function phaseDetail(event: { phase?: string; imgIndex?: number; imgTotal?: number; message?: string } | undefined): string {
  if (event?.phase === 'parsing') return '解析中';
  if (event?.phase === 'extracting') return event.imgTotal ? `共 ${event.imgTotal} 张图` : '抽取内容';
  if (event?.phase === 'vlm') return `识图 ${event.imgIndex || 0}/${event.imgTotal || 0}`;
  if (event?.phase === 'assembling') return '生成 Markdown';
  if (event?.phase === 'done') return '已完成';
  return event?.message || '处理中';
}

function DocProviderSelect({
  registry,
  disabled,
  onChange,
}: {
  readonly registry: ProviderSnapshot | null;
  readonly disabled?: boolean;
  readonly onChange: (id: string | null) => void;
}): React.ReactElement {
  const selectedId = registry?.active.excel ?? '';
  const items = React.useMemo<readonly ChoiceItem[]>(() => {
    const providers = (registry?.connections ?? []).filter(p => supportsProviderClient(p, 'excel'));
    const channels = groupSubscriptionConnections(providers, selectedId, true);
    const providerItems: ChoiceItem[] = channels.map(p => ({
      id: p.id,
      label: p.subscriptionAccountId
        ? (subscriptionPlatformForAccount(p.subscriptionAccountId) === 'chatgpt'
          ? (p.subscriptionAccountId.startsWith('official-chatgpt') ? 'ChatGPT 官方登录' : 'ChatGPT API 授权')
          : subscriptionServiceNames[subscriptionPlatformForAccount(p.subscriptionAccountId)])
        : p.displayName,
    }));
    return [
      { id: NO_VLM_PROVIDER_ID, label: '不启用图片识别' },
      ...providerItems,
    ];
  }, [registry, selectedId]);
  const knownItem = items.find(item => item.id === selectedId);
  const footerActions = React.useMemo<readonly ChoiceFooterAction[]>(() => [
    {
      id: 'add-api-service',
      label: '添加 API 服务',
      icon: <Plus size={14} aria-hidden="true" />,
      onClick: trigger => openConfiguration(trigger, 'services'),
    },
    {
      id: 'add-subscription-account',
      label: '登录官方或订阅账号',
      icon: <Plus size={14} aria-hidden="true" />,
      onClick: trigger => openConfiguration(trigger, 'accounts', null),
    },
  ], []);
  return (
    <div className="xwx-combobox provider-choice" data-missing={registry && selectedId && !knownItem ? '' : undefined}>
      <ChoiceSelect
        items={items}
        value={selectedId || NO_VLM_PROVIDER_ID}
        label="文档识图使用的模型服务"
        placeholder={selectedId ? '所选服务已移除' : '不启用图片识别'}
        footerActions={footerActions}
        disabled={disabled || !registry}
        onChange={id => onChange(id === NO_VLM_PROVIDER_ID ? null : id)}
      />
    </div>
  );
}

function DocModelSelect({
  providerSelected,
  value,
  catalog,
  disabled,
  onChange,
}: {
  readonly providerSelected: boolean;
  readonly value: string;
  readonly catalog: readonly ModelCatalogEntry[];
  readonly disabled?: boolean;
  readonly onChange: (modelId: string) => void;
}): React.ReactElement {
  const sorted = React.useMemo(() => selectableModelIds(catalog), [catalog]);
  const unavailable = catalog.some(model => model.id === value && isUnavailableModel(model));
  const nonConversational = isNonConversationalModel(catalog.find(model => model.id === value) ?? { id: value });
  const choices = React.useMemo(
    () => [...new Set(value && !unavailable && !nonConversational && !sorted.includes(value) ? [value, ...sorted] : sorted)],
    [value, unavailable, nonConversational, sorted],
  );
  const items = React.useMemo<readonly ChoiceItem[]>(() => [
    { id: '', label: '不启用图片识别' },
    ...choices.map(mid => ({
      id: mid,
      label: <span className="model-choice-content"><span className="model-option-id">{mid}</span></span>,
    })),
  ], [choices]);
  const effectiveDisabled = disabled || !providerSelected;
  return (
    <div data-excel-model="" data-value={providerSelected ? value : ''} className="xwx-combobox">
      <ChoiceSelect
        label="识别模型"
        menuClassName="model-choice-positioner"
        value={providerSelected ? (value || '') : null}
        selectedLabel={providerSelected && unavailable
          ? <span className="model-choice-content"><span className="model-option-id">{value}</span><span className="model-note-badge ml-auto font-sans">已下线</span></span>
          : providerSelected && nonConversational
            ? <span className="model-choice-content"><span className="model-option-id">{value}</span></span>
            : undefined}
        items={providerSelected ? items : []}
        placeholder={providerSelected ? '不启用图片识别' : '请先选择模型服务'}
        disabled={effectiveDisabled}
        onChange={onChange}
      />
    </div>
  );
}

export function DocExportTool({
  active,
  expanded,
  setExpanded,
  allowDrop,
  onBusyChange,
}: DocExportToolProps): React.ReactElement {
  const bridge = useBridge();
  const previewFeishuLab = React.useMemo(() => {
    if (isDesktop()) return { enabled: false, scenario: 'normal' as PreviewLabScenario };
    const params = new URLSearchParams(window.location.search);
    const raw = (params.get('feishu') || '').trim() as PreviewLabScenario;
    const valid = PREVIEW_LAB_SCENARIOS.some(s => s.id === raw);
    const enabled = params.has('feishu-lab') || valid;
    return { enabled, scenario: valid ? raw : ('normal' as PreviewLabScenario) };
  }, []);

  const [labScenario, setLabScenario] = React.useState<PreviewLabScenario>(previewFeishuLab.scenario);
  const [labResetKey, setLabResetKey] = React.useState(0);
  const [docMode, setDocMode] = React.useState<DocSourceMode>('feishu');
  const [pendingFeishuLinks, setPendingFeishuLinks] = React.useState('');
  const [pendingFeishuHtml, setPendingFeishuHtml] = React.useState('');
  const [feishuRunning, setFeishuRunning] = React.useState(false);
  const [feishuConfig, setFeishuConfig] = React.useState<FeishuExportConfig>(DEFAULT_FEISHU_CONFIG);
  const [feishuAuthStatus, setFeishuAuthStatus] = React.useState<FeishuAuthStatus | null>(null);
  const [feishuAuthBusy, setFeishuAuthBusy] = React.useState(false);
  const [feishuAuthStatusText, setFeishuAuthStatusText] = React.useState('');
  const [choosingOutputDir, setChoosingOutputDir] = React.useState(false);
  const [customAppOpen, setCustomAppOpen] = React.useState(false);
  const [customAppId, setCustomAppId] = React.useState('');
  const [customAppSecret, setCustomAppSecret] = React.useState('');
  const [savingCustomApp, setSavingCustomApp] = React.useState(false);
  const feishuLoadedRef = React.useRef(false);
  const [feishuVlmScope, setFeishuVlmScope] = React.useState<FeishuVlmScope>(() => {
    try {
      return localStorage.getItem('xwx.feishuVlmScope') === 'whiteboards' ? 'whiteboards' : 'all';
    } catch {
      return 'all';
    }
  });

  const [settingsOpen, setSettingsOpen] = React.useState(false);
  const excelSettingsRef = React.useRef<HTMLDivElement>(null);
  const excelPreviewRef = React.useRef<HTMLDivElement>(null);
  const prepareExcelSettings = useDisclosureMotion(excelSettingsRef, settingsOpen);
  const [providerModels, setProviderModels] = React.useState<readonly ModelCatalogEntry[]>([]);
  const [providerModelsError, setProviderModelsError] = React.useState('');
  const [providerModelsReload, setProviderModelsReload] = React.useState(0);
  const [providerBusy, setProviderBusy] = React.useState(false);
  const providerBusyRef = React.useRef(false);
  const excelProviderId = bridge.providers?.selected.excel;
  const excelProvider = bridge.providers?.connections.find(provider => provider.id === excelProviderId);

  React.useEffect(() => {
    let alive = true;
    if (!active || !expanded) return;
    setProviderModels([]);
    setProviderModelsError('');
    if (excelProviderId) void bridge.api.fetchProviderModels({ providerId: excelProviderId }).then(models => {
      if (alive) setProviderModels(models);
    }).catch(error => {
      if (alive) setProviderModelsError(modelCatalogFailureMessage(error));
    });
    return () => { alive = false; };
  }, [active, expanded, bridge.api, excelProviderId, excelProvider?.adapter, excelProvider?.baseUrl, excelProvider?.bearerToken, providerModelsReload]);

  const [modelSelections, setModelSelections] = React.useState<ReadonlyMap<string, string>>(() => new Map());
  const excelModel = React.useMemo(() => {
    const id = excelProviderId;
    if (!id) return '';
    if (modelSelections.has(id)) return modelSelections.get(id)!;
    try {
      const saved = localStorage.getItem(`xwx.excelModel.${id}`);
      return saved ?? '';
    } catch { return ''; }
  }, [excelProviderId, modelSelections]);
  const vlmEnabled = Boolean(excelProviderId && excelModel.trim());
  const [files, setFiles] = React.useState<ExcelFileRow[]>([]);
  const [running, setRunning] = React.useState(false);
  const [dragging, setDragging] = React.useState(false);
  const [previewFile, setPreviewFile] = React.useState<{ name: string; content: string } | null>(null);
  const prepareExcelPreview = useDisclosureMotion(excelPreviewRef, Boolean(previewFile));
  const [previewLoadingPath, setPreviewLoadingPath] = React.useState('');
  const [copyLoadingKey, setCopyLoadingKey] = React.useState('');
  const [copiedKeys, setCopiedKeys] = React.useState<ReadonlySet<string>>(() => new Set());
  const [choosing, setChoosing] = React.useState(false);
  const [canceling, setCanceling] = React.useState(false);

  const jobIdRef = React.useRef('');
  const runningRef = React.useRef(false);
  const choosingRef = React.useRef(false);
  const cancelingRef = React.useRef(false);
  const selectionEpochRef = React.useRef(0);
  const previewRequestRef = React.useRef(0);
  const mountedRef = React.useRef(true);
  const expandedRef = React.useRef(expanded);
  expandedRef.current = expanded;
  const lastConsumedPasteIdRef = React.useRef(0);
  const copyTimersRef = React.useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());

  React.useEffect(() => {
    mountedRef.current = true;
    const timers = copyTimersRef.current;
    return () => {
      mountedRef.current = false;
      previewRequestRef.current++;
      selectionEpochRef.current++;
      jobIdRef.current = '';
      for (const timer of timers.values()) clearTimeout(timer);
      timers.clear();
    };
  }, []);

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
    const status: DocExportBusyStatus = running ? 'excel' : feishuRunning ? 'feishu' : null;
    onBusyChange?.(status);
    if (typeof window !== 'undefined') {
      window.dispatchEvent(new CustomEvent<DocExportBusyStatus>('xwxdeck:doc-export-busy', { detail: status }));
    }
  }, [running, feishuRunning, onBusyChange]);

  // Live progress subscription (desktop only).
  React.useEffect(() => {
    const off = bridge.api.onExcelProgress(progress => {
      if (!runningRef.current || (progress as { jobId?: string }).jobId !== jobIdRef.current) return;
      const idx = Number(progress.fileIndex) || 0;
      setFiles(prev => prev.map((f, i) => i === idx
        ? { ...f, status: 'running', detail: phaseDetail(progress.event) }
        : f));
    });
    return off;
  }, [bridge.api]);

  const setModel = React.useCallback((id: string) => {
    const providerId = bridge.providers?.selected.excel ?? 'none';
    setModelSelections(previous => new Map(previous).set(providerId, id));
    try {
      localStorage.setItem(`xwx.excelModel.${providerId}`, id);
      showToast(id ? '图片识别模型已保存' : '已关闭图片识别', 'success');
    } catch {
      showToast('无法保存图片识别模型；本次页面暂可使用，重启后可能丢失', 'error');
    }
  }, [bridge.providers?.selected.excel]);

  React.useEffect(() => {
    if (!bridge.api.onFeishuProgress) return undefined;
    return bridge.api.onFeishuProgress(event => {
      if (event.jobId !== '__auth__') return;
      if (event.phase === 'downloading' && event.message) {
        setFeishuAuthStatusText(event.message);
      }
    });
  }, [bridge.api]);

  React.useEffect(() => {
    if (!active || !expanded || feishuLoadedRef.current || !bridge.api.feishuExport) return;
    feishuLoadedRef.current = true;
    void bridge.api.feishuExport('getConfig')
      .then(raw => {
        if (mountedRef.current && raw) setFeishuConfig(raw as FeishuExportConfig);
      })
      .catch(() => undefined);
    void bridge.api.feishuExport('getAuthStatus')
      .then(raw => {
        if (mountedRef.current && raw) setFeishuAuthStatus(raw as FeishuAuthStatus);
      })
      .catch(() => undefined);
  }, [active, expanded, bridge.api]);

  const patchFeishuConfig = React.useCallback(async (patch: Partial<FeishuExportConfig>) => {
    if (!bridge.api.feishuExport) return null;
    try {
      const saved = await bridge.api.feishuExport('saveConfig', patch as Record<string, unknown>) as FeishuExportConfig;
      if (mountedRef.current && saved) setFeishuConfig(saved);
      return saved;
    } catch (error) {
      showToast(conversionError(error, '保存导出设置失败'), 'error');
      return null;
    }
  }, [bridge.api]);

  const updateFeishuVlmScope = React.useCallback((scope: FeishuVlmScope) => {
    setFeishuVlmScope(scope);
    try {
      localStorage.setItem('xwx.feishuVlmScope', scope);
    } catch {
      // Ignore storage failures.
    }
  }, []);

  const handleFeishuAuthorize = React.useCallback(async (force: boolean) => {
    if (feishuAuthBusy) {
      void bridge.api.feishuExport('cancelAuth').catch(() => undefined);
      return;
    }
    setFeishuAuthBusy(true);
    setFeishuAuthStatusText(feishuAuthStatus?.toolInstalled === false ? '正在准备飞书导出组件' : '');
    try {
      const status = await bridge.api.feishuExport('authorize', { force }) as FeishuAuthStatus;
      if (!mountedRef.current) return;
      setFeishuAuthStatus(status);
      showToast(status.userName ? `已连接飞书（${status.userName}）` : '飞书授权成功', 'success');
    } catch (error) {
      if (mountedRef.current) showToast(conversionError(error, '飞书授权未完成'), 'error');
    } finally {
      if (mountedRef.current) {
        setFeishuAuthBusy(false);
        setFeishuAuthStatusText('');
      }
    }
  }, [feishuAuthBusy, feishuAuthStatus?.toolInstalled, bridge.api]);

  const applyLabScenario = React.useCallback(async (next: PreviewLabScenario) => {
    if (isDesktop() || !bridge.api.feishuExport) return;
    setLabScenario(next);
    setDocMode('feishu');
    setLabResetKey(k => k + 1);
    const status = await bridge.api.feishuExport('__setPreviewScenario', { scenario: next }).catch(() => null) as FeishuAuthStatus | null;
    if (!mountedRef.current) return;
    if (status) setFeishuAuthStatus(status);
    if (next === 'model-error') {
      prepareExcelSettings();
      setSettingsOpen(true);
      const firstId = bridge.providers?.connections.find(p => supportsProviderClient(p, 'excel'))?.id ?? null;
      if (firstId && bridge.providers?.selected.excel !== firstId) {
        const providers = await bridge.api.switchClientProvider({ client: 'excel', providerId: firstId }).catch(() => null);
        if (mountedRef.current && providers) bridge.patch({ providers });
      }
      if (mountedRef.current) setProviderModelsError('连接模型服务超时，请检查网络或 API 密钥');
      return;
    }
    setProviderModelsError('');
    if (next === 'first-run' || next === 'download-fail' || next === 'auth-fail' || next === 'partial-warn' || next === 'normal') {
      setPendingFeishuLinks(SAMPLE_FEISHU_LINK);
    }
  }, [bridge, prepareExcelSettings]);

  const handleOpenCustomApp = React.useCallback(() => {
    setCustomAppOpen(open => {
      const next = !open;
      if (next) {
        setCustomAppId(feishuConfig.appId);
        setCustomAppSecret(feishuConfig.appSecret);
      }
      return next;
    });
  }, [feishuConfig.appId, feishuConfig.appSecret]);

  const handleSaveCustomApp = React.useCallback(async (restoreDefault = false) => {
    if (savingCustomApp || feishuRunning) return;
    const nextId = restoreDefault ? '' : customAppId.trim();
    const nextSecret = restoreDefault ? '' : customAppSecret.trim();
    if (!restoreDefault && Boolean(nextId) !== Boolean(nextSecret)) {
      showToast('请同时填写 App ID 和 App Secret', 'error');
      return;
    }
    setSavingCustomApp(true);
    try {
      const saved = await patchFeishuConfig({ appId: nextId, appSecret: nextSecret });
      if (!mountedRef.current || !saved) return;
      setCustomAppId(saved.appId);
      setCustomAppSecret(saved.appSecret);
      setCustomAppOpen(false);
      if (bridge.api.feishuExport) {
        const status = await bridge.api.feishuExport('getAuthStatus').catch(() => null) as FeishuAuthStatus | null;
        if (mountedRef.current && status) setFeishuAuthStatus(status);
      }
      showToast(nextId ? '已保存飞书应用配置' : '已清除飞书应用配置', 'success');
    } finally {
      if (mountedRef.current) setSavingCustomApp(false);
    }
  }, [savingCustomApp, feishuRunning, customAppId, customAppSecret, patchFeishuConfig, bridge.api]);

  const handleFeishuClearAuth = React.useCallback(async () => {
    try {
      const status = await bridge.api.feishuExport('clearAuth') as FeishuAuthStatus;
      if (mountedRef.current) {
        setFeishuAuthStatus(status);
        showToast('已清除飞书登录状态', 'success');
      }
    } catch (error) {
      showToast(conversionError(error, '清除授权失败'), 'error');
    }
  }, [bridge.api]);

  const handleChooseOutputDir = React.useCallback(async () => {
    if (choosingOutputDir || runningRef.current || feishuRunning || !bridge.api.feishuExport) return;
    setChoosingOutputDir(true);
    try {
      const chosen = await bridge.api.feishuExport('chooseOutputDir', { currentDir: feishuConfig.outputDir }) as string | null;
      if (mountedRef.current && chosen) {
        await patchFeishuConfig({ outputDir: chosen });
      }
    } catch (error) {
      showToast(conversionError(error, '无法选择导出目录'), 'error');
    } finally {
      if (mountedRef.current) setChoosingOutputDir(false);
    }
  }, [choosingOutputDir, feishuRunning, feishuConfig.outputDir, bridge.api, patchFeishuConfig]);

  const startConversion = React.useCallback(async (paths: readonly string[]) => {
    if (!mountedRef.current || runningRef.current) return;
    if (providerBusyRef.current) {
      showToast('正在保存模型服务，请稍后再选择文件', 'info');
      return;
    }
    const clean = [...new Set(paths.map(p => p.trim()).filter(Boolean))].filter(p => /\.(xlsx|csv)$/i.test(p));
    if (!clean.length) {
      showToast('请选择 .xlsx 或 .csv 文件', 'error');
      return;
    }
    const jobId = `excel-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
    jobIdRef.current = jobId;
    runningRef.current = true;
    cancelingRef.current = false;
    selectionEpochRef.current++;
    previewRequestRef.current++;
    const initial: ExcelFileRow[] = clean.map((p, i) => ({
      path: p,
      name: fileName(p),
      status: i === 0 ? 'running' : 'waiting',
      detail: i === 0 ? '准备中' : '等待中',
      outputPath: '',
    }));
    setFiles(initial);
    setPreviewFile(null);
    setPreviewLoadingPath('');
    setCanceling(false);
    setRunning(true);
    try {
      const outputDir = feishuConfig.outputDir.trim() || undefined;
      const result = await bridge.api.convertExcelFiles({
        providerId: bridge.providers?.selected.excel ?? null,
        jobId,
        paths: clean,
        ...(outputDir ? { outputDir } : {}),
        vlmEnabled,
        modelId: excelModel,
      });
      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      const results: readonly ExcelMarkdownFileResult[] = Array.isArray(result?.results) ? result.results : [];
      setFiles(prev => prev.map(f => {
        const converted = results.find(r => r.inputPath === f.path);
        if (!converted) return { ...f, status: 'error', detail: result?.canceled ? '已取消' : '未完成' };
        const warnings = converted.warnings ?? [];
        return {
          ...f,
          status: converted.ok ? (warnings.length ? 'warn' : 'ok') : 'error',
          detail: converted.ok ? '已完成' : (converted.error || '转换失败'),
          outputPath: converted.outputPath || '',
        };
      }));
    } catch (error) {
      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      const detail = conversionError(error, 'Excel 转换失败');
      setFiles(prev => prev.map(f => (f.status === 'ok' || f.status === 'warn')
        ? f
        : { ...f, status: 'error', detail }));
    } finally {
      if (mountedRef.current && jobIdRef.current === jobId) {
        jobIdRef.current = '';
        runningRef.current = false;
        cancelingRef.current = false;
        setRunning(false);
        setCanceling(false);
      }
    }
  }, [bridge.api, bridge.providers?.selected.excel, feishuConfig.outputDir, vlmEnabled, excelModel]);

  const startConversionRef = React.useRef(startConversion);
  React.useLayoutEffect(() => { startConversionRef.current = startConversion; }, [startConversion]);

  const handleChoose = React.useCallback(async () => {
    if (choosingRef.current || runningRef.current) return;
    choosingRef.current = true;
    setChoosing(true);
    const epoch = selectionEpochRef.current;
    try {
      const chosen = await bridge.api.chooseExcelFiles();
      if (mountedRef.current && epoch === selectionEpochRef.current && chosen.length) {
        await startConversionRef.current(chosen);
      }
    } catch {
      if (mountedRef.current && epoch === selectionEpochRef.current) showToast('无法选择文件', 'error');
    } finally {
      choosingRef.current = false;
      if (mountedRef.current) setChoosing(false);
    }
  }, [bridge.api]);

  const handleCancel = React.useCallback(() => {
    const jobId = jobIdRef.current;
    if (!jobId || cancelingRef.current) return;
    cancelingRef.current = true;
    setCanceling(true);
    void bridge.api.cancelExcelConversion(jobId).catch(error => {
      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      cancelingRef.current = false;
      setCanceling(false);
      showToast('取消失败，请重试', 'error', undefined, { description: conversionError(error, 'Excel 转换失败') });
    });
  }, [bridge.api]);

  const handleReset = React.useCallback(() => {
    if (runningRef.current) return;
    selectionEpochRef.current++;
    previewRequestRef.current++;
    setFiles([]);
    jobIdRef.current = '';
    setPreviewFile(null);
    setPreviewLoadingPath('');
  }, []);

  const handlePreview = React.useCallback(async (file: ExcelFileRow) => {
    const request = ++previewRequestRef.current;
    setPreviewLoadingPath(file.outputPath);
    try {
      const content = await bridge.api.readExcelOutput(file.outputPath);
      if (!mountedRef.current || previewRequestRef.current !== request) return;
      setPreviewFile({ name: file.name, content: content || '文件为空' });
    } catch {
      if (mountedRef.current && previewRequestRef.current === request) showToast('无法读取 Markdown', 'error');
    } finally {
      if (mountedRef.current && previewRequestRef.current === request) setPreviewLoadingPath('');
    }
  }, [bridge.api]);

  const handleOpen = React.useCallback(async (outputPath: string) => {
    try {
      await bridge.api.openExcelOutput(outputPath);
    } catch {
      showToast('无法打开输出位置', 'error');
    }
  }, [bridge.api]);

  const handleCopyExcelContent = React.useCallback(async (file: ExcelFileRow, key: string) => {
    if (!file.outputPath || copyLoadingKey === key) return;
    setCopyLoadingKey(key);
    try {
      const content = await bridge.api.readExcelOutput(file.outputPath);
      if (!mountedRef.current) return;
      if (typeof content !== 'string' || !content) {
        showToast('Markdown 文件为空', 'info');
        return;
      }
      const res = await copyTextToClipboard(bridge.api.copyText, content);
      if (!mountedRef.current) return;
      if (res.ok) {
        flashCopied(key);
        showToast('已复制 Markdown 正文', 'success', 'excel-copy-feedback');
      } else {
        showToast(conversionError(res.error, '复制正文失败'), 'error');
      }
    } catch (error) {
      if (mountedRef.current) showToast(conversionError(error, '无法读取 Markdown'), 'error');
    } finally {
      if (mountedRef.current) setCopyLoadingKey(cur => (cur === key ? '' : cur));
    }
  }, [bridge.api, copyLoadingKey, flashCopied]);

  const handleCopyExcelPath = React.useCallback(async (outputPath: string, key: string) => {
    if (!outputPath) return;
    const res = await copyTextToClipboard(bridge.api.copyText, outputPath);
    if (!mountedRef.current) return;
    if (res.ok) {
      flashCopied(key);
      showToast('已复制输出路径', 'success', 'excel-copy-feedback');
    } else {
      showToast(conversionError(res.error, '复制路径失败'), 'error');
    }
  }, [bridge.api.copyText, flashCopied]);

  const handleCopyAllExcelPaths = React.useCallback(async () => {
    const paths = files
      .filter(f => (f.status === 'ok' || f.status === 'warn') && Boolean(f.outputPath))
      .map(f => f.outputPath);
    if (paths.length < 2) return;
    const res = await copyTextToClipboard(bridge.api.copyText, paths.join('\n'));
    if (!mountedRef.current) return;
    if (res.ok) {
      flashCopied('all-paths');
      showToast(`已复制 ${paths.length} 个输出路径`, 'success', 'excel-copy-feedback');
    } else {
      showToast(conversionError(res.error, '复制路径失败'), 'error');
    }
  }, [bridge.api.copyText, files, flashCopied]);

  const handleCopyExcelPreview = React.useCallback(async () => {
    if (!previewFile?.content) return;
    const res = await copyTextToClipboard(bridge.api.copyText, previewFile.content);
    if (!mountedRef.current) return;
    if (res.ok) {
      flashCopied('preview-md');
      showToast('已复制 Markdown 正文', 'success', 'excel-copy-feedback');
    } else {
      showToast(conversionError(res.error, '复制正文失败'), 'error');
    }
  }, [bridge.api.copyText, flashCopied, previewFile?.content]);

  const applyPendingFeishuPaste = React.useCallback((payload: FeishuPastePayload | undefined, clearWindowSlot: boolean) => {
    if (!payload?.text || payload.id === lastConsumedPasteIdRef.current) return;
    if (Date.now() - payload.at > FEISHU_PASTE_TTL_MS) return;
    lastConsumedPasteIdRef.current = payload.id;
    if (clearWindowSlot && typeof window !== 'undefined') {
      const win = window as PendingFeishuWindow;
      if (win.__xwxPendingFeishuPaste?.id === payload.id) {
        delete win.__xwxPendingFeishuPaste;
      }
    }
    setPendingFeishuLinks(payload.text);
    setPendingFeishuHtml(payload.html ?? '');
    setDocMode('feishu');
  }, []);

  React.useEffect(() => {
    if (!active || !expanded || typeof window === 'undefined') return;
    const pending = (window as PendingFeishuWindow).__xwxPendingFeishuPaste;
    if (pending) applyPendingFeishuPaste(pending, true);
  }, [active, expanded, applyPendingFeishuPaste]);

  React.useEffect(() => {
    if (typeof window === 'undefined') return undefined;
    const onGlobalFeishuPaste = (event: Event) => {
      if (!active) return;
      const payload = (event as CustomEvent<FeishuPastePayload>).detail;
      // Clear the window handoff slot once this instance is already expanded.
      applyPendingFeishuPaste(payload, expandedRef.current);
    };
    window.addEventListener(FEISHU_PASTE_EVENT, onGlobalFeishuPaste);
    return () => window.removeEventListener(FEISHU_PASTE_EVENT, onGlobalFeishuPaste);
  }, [active, applyPendingFeishuPaste]);

  React.useEffect(() => {
    const drop = (event: Event) => {
      const otherToolOpen = typeof document !== 'undefined'
        && Boolean(document.querySelector('#tool-panel-sms, .tp-device, .tp-choose, .tp-guide'));
      const dropAllowed = allowDrop ?? !otherToolOpen;
      if (!active || !dropAllowed || runningRef.current) return;
      const paths = (event as CustomEvent<unknown>).detail;
      if (Array.isArray(paths) && paths.some(path => typeof path === 'string' && /\.(xlsx|csv)$/i.test(path))) {
        setExpanded(true);
        setDocMode('excel');
        setDragging(false);
      }
      if (Array.isArray(paths)) void startConversion(paths.filter((path): path is string => typeof path === 'string'));
    };
    window.addEventListener('xwxdeck:excel-native-drop', drop);
    return () => window.removeEventListener('xwxdeck:excel-native-drop', drop);
  }, [active, allowDrop, setExpanded, startConversion]);

  const onDrop = React.useCallback((e: React.DragEvent) => {
    e.preventDefault();
    setDragging(false);
    const paths = [...(e.dataTransfer?.files || [])]
      .map(f => bridge.api.getPathForFile?.(f) || '')
      .filter(Boolean);
    if (paths.length) {
      setDocMode('excel');
      void startConversion(paths);
    }
  }, [bridge.api, startConversion]);

  const handleWorkspacePaste = React.useCallback((e: React.ClipboardEvent) => {
    if (e.defaultPrevented || docMode !== 'excel' || runningRef.current) return;
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA') return;
    const text = e.clipboardData?.getData('text') || '';
    const html = e.clipboardData?.getData('text/html') || '';
    if (isFeishuSourceText(text)) {
      e.preventDefault();
      setPendingFeishuLinks(text);
      setPendingFeishuHtml(html);
      setDocMode('feishu');
      showToast('已识别飞书链接', 'info', 'feishu-paste-detected');
    }
  }, [docMode]);

  const consumePendingFeishuLinks = React.useCallback(() => {
    setPendingFeishuLinks('');
    setPendingFeishuHtml('');
  }, []);

  const finished = files.filter(f => ['ok', 'warn', 'error'].includes(f.status)).length;
  const completedExcelPathsCount = files.filter(f => (f.status === 'ok' || f.status === 'warn') && Boolean(f.outputPath)).length;
  const failed = files.filter(f => f.status === 'error').length;
  const progressTitle = running ? (canceling ? '正在取消' : '转换中') : failed ? `${failed} 个失败` : '已完成';
  const excelHeaderMeta = files.length > 1 ? `${finished} / ${files.length}` : '';
  const excelModels = React.useMemo(() => {
    const visionTagged = providerModels.filter(model => (
      isUnavailableModel(model) || isNonConversationalModel(model) || model.vision === true || model.inputModalities?.includes('image')
    ));
    const hasSelectableVision = visionTagged.some(model => !isUnavailableModel(model) && !isNonConversationalModel(model));
    return hasSelectableVision ? visionTagged : providerModels;
  }, [providerModels]);
  const anyDocBusy = running || feishuRunning;

  return (
    <div id="tool-panel-excel" onPaste={handleWorkspacePaste}>
      <header className="tp-head">
        <button type="button" className="tp-back" aria-label="返回工具" title="返回工具" onClick={() => setExpanded(false)}><ChevronLeft /></button>
        <h1>文档转 Markdown</h1>
        <div className="tp-head-actions">
          {docMode === 'feishu' && feishuAuthStatus?.authorized && (
            <span className="feishu-auth-label">
              {feishuAuthStatus.userName || '已授权飞书'}
            </span>
          )}
          {docMode === 'feishu' && !feishuAuthStatus?.authorized && (
            feishuAuthBusy ? (
              <Button
                variant="danger-ghost"
                size="sm"
                type="button"
                disabled={feishuRunning}
                onClick={() => void handleFeishuAuthorize(false)}
              >
                {feishuAuthStatusText || '取消授权'}
              </Button>
            ) : (
              <button
                className="tp-plain"
                type="button"
                disabled={feishuRunning}
                onClick={() => void handleFeishuAuthorize(false)}
              >
                连接飞书
              </button>
            )
          )}
          <button
            className="tp-plain"
            type="button"
            id="excelSettingsBtn"
            aria-expanded={settingsOpen}
            aria-controls="excelSettings"
            onClick={() => { prepareExcelSettings(); setSettingsOpen(o => !o); }}
          >
            <Settings2 /> 设置
          </button>
        </div>
      </header>

      <div className="docmd-mode-bar">
        <Tabs
          value={docMode}
          onValueChange={next => setDocMode(next as DocSourceMode)}
          className="docmd-tabs"
        >
          <TabsList aria-label="文档来源">
            <TabsTab value="feishu">飞书文档</TabsTab>
            <TabsTab value="excel">Excel 表格</TabsTab>
          </TabsList>
        </Tabs>
      </div>

      <div ref={excelSettingsRef} className="excel-settings" id="excelSettings" data-open={settingsOpen ? 'true' : 'false'}>
        <div className="field-row">
          <span className="fr-label">导出目录</span>
          <div className="fr-value">
            <button
              type="button"
              id="docOutputDirBtn"
              className="feishu-dir-btn docmd-settings-dir"
              title={feishuConfig.outputDir.trim() || '选择导出目录'}
              disabled={choosingOutputDir || anyDocBusy}
              onClick={() => void handleChooseOutputDir()}
            >
              <Folder aria-hidden="true" />
              <span className={feishuConfig.outputDir.trim() ? 'mono' : undefined}>
                {choosingOutputDir ? '选择中…' : (feishuConfig.outputDir.trim() || '选择导出目录')}
              </span>
            </button>
          </div>
        </div>
        <div className="field-row">
          <span className="fr-label">模型服务</span>
          <div className="fr-value">
            <DocProviderSelect
              registry={bridge.providers}
              disabled={anyDocBusy || providerBusy}
              onChange={id => {
                if (providerBusyRef.current) return;
                providerBusyRef.current = true;
                setProviderBusy(true);
                void bridge.api.switchClientProvider({ client: 'excel', providerId: id }).then(providers => {
                  bridge.patch({ providers });
                  if (id === null) showToast('已关闭图片识别', 'success');
                }).catch(error => showToast(error.message, 'error')).finally(() => {
                  providerBusyRef.current = false;
                  setProviderBusy(false);
                });
              }}
            />
          </div>
        </div>
        <div className="field-row">
          <span className="fr-label">识别模型</span>
          <div className="fr-value">
            <DocModelSelect
              providerSelected={Boolean(excelProviderId)}
              value={excelModel}
              catalog={excelModels}
              disabled={anyDocBusy || providerBusy}
              onChange={setModel}
            />
          </div>
        </div>
        {docMode === 'feishu' && vlmEnabled && (
          <div className="field-row">
            <span className="fr-label">飞书识图范围</span>
            <div className="fr-value">
              <SegmentedControl
                label="飞书识图范围"
                value={feishuVlmScope}
                disabled={feishuRunning}
                options={[
                  { value: 'all', label: '全部图片' },
                  { value: 'whiteboards', label: '仅白板' },
                ]}
                onValueChange={updateFeishuVlmScope}
              />
            </div>
          </div>
        )}
        {docMode === 'feishu' && (
          <>
            <div className="field-row">
              <span className="fr-label">同时导出子页面</span>
              <div className="fr-value">
                <Switch
                  aria-label="同时导出子页面"
                  checked={feishuConfig.includeWikiChildren}
                  disabled={feishuRunning}
                  onCheckedChange={checked => void patchFeishuConfig({ includeWikiChildren: Boolean(checked) })}
                />
              </div>
            </div>
            <div className="field-row">
              <span className="fr-label">导出正文外链</span>
              <div className="fr-value">
                <ChoiceSelect
                  label="导出正文外链"
                  value={String(feishuConfig.maxDepth)}
                  items={FEISHU_EXTERNAL_DEPTH_CHOICES}
                  disabled={feishuRunning}
                  onChange={id => void patchFeishuConfig({ maxDepth: Number(id) })}
                />
              </div>
            </div>
            <div className="field-row">
              <span className="fr-label">飞书账号</span>
              <div className="fr-value feishu-account-actions">
                {feishuAuthBusy ? (
                  <Button variant="danger-ghost" size="sm" type="button" disabled={feishuRunning} onClick={() => void handleFeishuAuthorize(false)}>
                    {feishuAuthStatusText || '取消授权'}
                  </Button>
                ) : feishuAuthStatus?.authorized ? (
                  <span className="feishu-account-name">
                    {feishuAuthStatus.userName || '已授权'}
                  </span>
                ) : feishuConfig.appId ? (
                  <Button variant="ghost" size="sm" type="button" disabled={feishuRunning} onClick={() => void handleFeishuAuthorize(false)}>
                    连接飞书
                  </Button>
                ) : (
                  <Button variant="ghost" size="sm" type="button" disabled={feishuRunning} onClick={handleOpenCustomApp}>
                    配置飞书应用
                  </Button>
                )}
                {!feishuAuthBusy && (
                  <Menu.Root>
                    <Menu.Trigger
                      type="button"
                      className="btn control-ghost control-icon feishu-account-more"
                      aria-label="飞书账号更多操作"
                      disabled={feishuRunning}
                    >
                      <Ellipsis size={15} aria-hidden="true" />
                    </Menu.Trigger>
                    <Menu.Portal>
                      <Menu.Positioner className="conversation-header-menu-positioner" align="end" sideOffset={4}>
                        <Menu.Popup className="conversation-header-menu provider-menu">
                          {feishuAuthStatus?.authorized && (
                            <Menu.Item
                              className="conversation-header-menu-item"
                              onClick={() => void handleFeishuAuthorize(true)}
                            >
                              重新授权
                            </Menu.Item>
                          )}
                          <Menu.Item
                            className="conversation-header-menu-item"
                            onClick={handleOpenCustomApp}
                          >
                            {feishuConfig.appId ? '管理飞书应用' : '配置飞书应用'}
                          </Menu.Item>
                          {feishuConfig.appId && (
                            <Menu.Item
                              className="conversation-header-menu-item"
                              onClick={() => void handleSaveCustomApp(true)}
                            >
                              清除应用配置
                            </Menu.Item>
                          )}
                          {feishuAuthStatus?.authorized && (
                            <Menu.Item
                              className="conversation-header-menu-item tp-remove-item"
                              data-danger="true"
                              onClick={() => void handleFeishuClearAuth()}
                            >
                              退出登录
                            </Menu.Item>
                          )}
                        </Menu.Popup>
                      </Menu.Positioner>
                    </Menu.Portal>
                  </Menu.Root>
                )}
              </div>
            </div>
            {customAppOpen && (
              <div className="feishu-custom-app-panel">
                <div className="feishu-custom-app-grid">
                  <label className="feishu-custom-app-field">
                    <span>App ID</span>
                    <input
                      type="text"
                      className="txt-input mono"
                      placeholder="cli_xxxxxxxxxxxxxxxx"
                      value={customAppId}
                      disabled={savingCustomApp || feishuRunning}
                      onChange={e => setCustomAppId(e.target.value)}
                    />
                  </label>
                  <label className="feishu-custom-app-field">
                    <span>App Secret</span>
                    <SecretInput
                      active={active && customAppOpen}
                      className="mono"
                      placeholder="输入飞书应用 App Secret"
                      value={customAppSecret}
                      disabled={savingCustomApp || feishuRunning}
                      onChange={e => setCustomAppSecret(e.target.value)}
                    />
                  </label>
                </div>
                <div className="feishu-custom-app-foot">
                  <span className="feishu-custom-app-hint">
                    回调地址 <code>http://127.0.0.1:8765/callback</code>
                  </span>
                  <div className="feishu-custom-app-btns">
                    {feishuConfig.appId && (
                      <Button variant="ghost" size="sm" type="button" disabled={savingCustomApp} onClick={() => void handleSaveCustomApp(true)}>
                        清除
                      </Button>
                    )}
                    <Button variant="ghost" size="sm" type="button" disabled={savingCustomApp} onClick={() => setCustomAppOpen(false)}>
                      取消
                    </Button>
                    <Button variant="default" size="sm" type="button" reserveLabel="保存中…" disabled={savingCustomApp} onClick={() => void handleSaveCustomApp(false)}>
                      {savingCustomApp ? '保存中…' : '保存'}
                    </Button>
                  </div>
                </div>
              </div>
            )}
          </>
        )}
        {providerModelsError && (
          <InlineErrorNotice
            className="excel-settings-error"
            message={`模型列表加载失败：${providerModelsError}`}
            source="doc-export:models"
            errorCode="doc_export_models_failed"
            actionLabel="重试"
            onAction={() => setProviderModelsReload(value => value + 1)}
          />
        )}
      </div>

      <div hidden={docMode !== 'excel'}>
        <div
          className="tp-drop"
          id="excelDropzone"
          data-drag={dragging ? 'true' : 'false'}
          hidden={files.length > 0}
          onDragEnter={e => { e.preventDefault(); setDragging(true); }}
          onDragOver={e => { e.preventDefault(); setDragging(true); }}
          onDragLeave={e => { e.preventDefault(); setDragging(false); }}
          onDrop={onDrop}
        >
          <FileUp aria-hidden="true" />
          <strong>拖入 Excel 文件</strong>
          <div className="tp-types"><span>xlsx</span><span>csv</span></div>
          <button className="tp-primary" type="button" id="excelChooseBtn" disabled={choosing || running} onClick={handleChoose}>{choosing ? '选择中…' : '选择文件'}</button>
        </div>

        <div className="excel-work" id="excelWork" data-open={files.length > 0 ? 'true' : 'false'}>
          <div className="feishu-work-head">
            <div className="feishu-work-status">
              {running && <LoaderCircle className="sync-button-spinner" aria-hidden="true" />}
              <strong id="excelProgressTitle">{progressTitle}</strong>
              {excelHeaderMeta && <span className="feishu-work-meta" id="excelProgressCount">{excelHeaderMeta}</span>}
            </div>
            {running && <Button variant="danger-ghost" size="sm" type="button" id="excelCancelBtn" disabled={canceling} onClick={handleCancel}>{canceling ? '取消中…' : '取消'}</Button>}
            {!running && (
              <div className="feishu-work-head-actions">
                {completedExcelPathsCount >= 2 && (
                  <Button
                    variant="ghost"
                    size="sm"
                    type="button"
                    reserveLabel="复制全部路径"
                    data-copied={copiedKeys.has('all-paths') ? 'true' : undefined}
                    onClick={() => void handleCopyAllExcelPaths()}
                  >
                    {copiedKeys.has('all-paths') ? '已复制' : '复制全部路径'}
                  </Button>
                )}
                <Button variant="ghost" size="sm" type="button" id="excelResetBtn" onClick={handleReset}>再转一批</Button>
              </div>
            )}
          </div>
          <div id="excelFileList">
            {files.map((f, i) => {
              const mdKey = `excel-md:${i}:${f.outputPath}`;
              const pathKey = `excel-path:${i}:${f.outputPath}`;
              const isMdCopied = copiedKeys.has(mdKey);
              const isMdCopying = copyLoadingKey === mdKey;
              const isPathCopied = copiedKeys.has(pathKey);
              return (
                <div key={i} className="excel-file" data-status={f.status}>
                  <div className="excel-file-main">
                    <span className="excel-file-name">{f.name}</span>
                    <span className="excel-file-detail">{f.detail}</span>
                  </div>
                  {f.outputPath && (
                    <div className="excel-file-actions">
                      <Button
                        variant="ghost"
                        size="sm"
                        type="button"
                        reserveLabel="读取中…"
                        disabled={previewLoadingPath === f.outputPath}
                        onClick={() => handlePreview(f)}
                      >
                        {previewLoadingPath === f.outputPath ? '读取中…' : '预览'}
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        type="button"
                        reserveLabel="复制正文"
                        data-copied={isMdCopied ? 'true' : undefined}
                        disabled={isMdCopying}
                        onClick={() => void handleCopyExcelContent(f, mdKey)}
                      >
                        {isMdCopying ? '读取中…' : isMdCopied ? '已复制' : '复制正文'}
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        type="button"
                        reserveLabel="复制路径"
                        data-copied={isPathCopied ? 'true' : undefined}
                        onClick={() => void handleCopyExcelPath(f.outputPath, pathKey)}
                      >
                        {isPathCopied ? '已复制' : '复制路径'}
                      </Button>
                      <Button variant="ghost" size="sm" type="button" onClick={() => handleOpen(f.outputPath)}>打开</Button>
                    </div>
                  )}
                  {f.status === 'error' && !f.outputPath && (
                    <div className="excel-file-actions">
                      <Button
                        variant="ghost"
                        size="sm"
                        type="button"
                        className="provider-text-action"
                        onClick={() => {
                          window.dispatchEvent(new CustomEvent('xwxdeck:navigate', { detail: 'settings' }));
                          window.dispatchEvent(new CustomEvent('xwxdeck:open-feedback', {
                            detail: { source: 'doc-export:excel', error: `${f.name}：${f.detail}`, errorCode: 'excel_convert_failed' },
                          }));
                        }}
                      >
                        反馈此问题
                      </Button>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
          <div ref={excelPreviewRef} className="excel-preview" id="excelPreview" data-open={previewFile ? 'true' : 'false'}>
            <div className="preview-head">
              <h2 id="excelPreviewTitle">{previewFile ? previewFile.name : 'Markdown 预览'}</h2>
              <div className="preview-head-actions">
                {previewFile && (
                  <Button
                    variant="ghost"
                    size="sm"
                    type="button"
                    reserveLabel="复制正文"
                    data-copied={copiedKeys.has('preview-md') ? 'true' : undefined}
                    onClick={() => void handleCopyExcelPreview()}
                  >
                    {copiedKeys.has('preview-md') ? '已复制' : '复制正文'}
                  </Button>
                )}
                <Button variant="ghost" size="sm" type="button" id="excelPreviewClose" onClick={() => { prepareExcelPreview(); previewRequestRef.current++; setPreviewLoadingPath(''); setPreviewFile(null); }}>关闭</Button>
              </div>
            </div>
            <pre id="excelPreviewText">{previewFile?.content ?? ''}</pre>
          </div>
        </div>
      </div>

      <FeishuExportPanel
        key={labResetKey}
        visible={docMode === 'feishu'}
        config={feishuConfig}
        onPatchConfig={patchFeishuConfig}
        initialLinks={pendingFeishuLinks}
        initialLinksHtml={pendingFeishuHtml}
        onConsumeInitialLinks={consumePendingFeishuLinks}
        providerId={excelProviderId ?? null}
        modelId={excelModel}
        vlmScope={feishuVlmScope}
        authStatus={feishuAuthStatus}
        onAuthStatusChange={setFeishuAuthStatus}
        onRunningChange={setFeishuRunning}
      />

      {!isDesktop() && previewFeishuLab.enabled && (
        <div className="feishu-preview-lab" id="feishuPreviewLab" aria-label="交互场景模拟">
          <div className="feishu-preview-lab-head">
            <strong>交互场景模拟（仅预览可见）</strong>
            <span>{PREVIEW_LAB_SCENARIOS.find(s => s.id === labScenario)?.note}</span>
          </div>
          <div className="feishu-preview-lab-actions">
            <button
              type="button"
              className="feishu-lab-btn"
              disabled={feishuRunning}
              onClick={() => { setDocMode('feishu'); setPendingFeishuLinks(SAMPLE_FEISHU_LINK); }}
            >
              填入示例链接
            </button>
            {PREVIEW_LAB_SCENARIOS.map(item => (
              <button
                key={item.id}
                type="button"
                className="feishu-lab-btn"
                data-active={labScenario === item.id ? 'true' : 'false'}
                disabled={feishuRunning}
                onClick={() => void applyLabScenario(item.id)}
              >
                {item.label}
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
