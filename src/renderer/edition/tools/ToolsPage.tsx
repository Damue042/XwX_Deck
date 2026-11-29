import { DeviceConsole } from './DeviceConsole';
import { Button } from '@/components/ui/button';
import { ProviderPicker } from '../../features/models/ProviderPicker';
import * as React from 'react';
import { ChevronLeft, FileUp, Settings2 } from 'lucide-react';
import type { ExcelMarkdownFileResult } from '@/bridge/types';
import { useBridge } from '@/bridge/store';
import { isDesktop } from '@/bridge/api';
import { showToast } from '@/lib/toast';
import { modelCatalogFailureMessage } from '../../../shared/modelCatalogError';
import { isUnavailableModel, isNonConversationalModel } from '../../../shared/modelAvailability';
import { ModelPicker } from '@/features/models/ModelPicker';

interface Props {
  readonly active: boolean;
}

type FileStatus = 'waiting' | 'running' | 'ok' | 'warn' | 'error';
interface ExcelFileRow {
  path: string;
  name: string;
  status: FileStatus;
  detail: string;
  percent: number;
  outputPath: string;
}

function fileName(p: string): string {
  return String(p || '').split(/[\\/]/).pop() || String(p || '');
}

function conversionError(error: unknown): string {
  const raw = error && typeof error === 'object' && typeof (error as { message?: unknown }).message === 'string'
    ? (error as { message: string }).message.split(/\r?\n/, 1)[0]?.trim() || ''
    : '';
  const message = raw
    .replace(/^Error invoking remote method '[^']+':\s*/u, '')
    .replace(/^(?:Error:\s*)+/u, '')
    .trim();
  return message || 'Excel 转换失败';
}

function phaseDetail(event: { phase?: string; imgIndex?: number; imgTotal?: number; message?: string } | undefined): string {
  if (event?.phase === 'parsing') return '解析中';
  if (event?.phase === 'extracting') return event.imgTotal ? `共 ${event.imgTotal} 张图` : '抽取内容';
  if (event?.phase === 'vlm') return `识图 ${event.imgIndex || 0}/${event.imgTotal || 0}`;
  if (event?.phase === 'assembling') return '生成 Markdown';
  if (event?.phase === 'done') return '已完成';
  return event?.message || '处理中';
}

function phasePercent(event: { phase?: string; imgIndex?: number; imgTotal?: number } | undefined): number {
  if (event?.phase === 'parsing') return 8;
  if (event?.phase === 'extracting') return 15;
  if (event?.phase === 'vlm') {
    const total = Number(event.imgTotal) || 0;
    return total ? 15 + Math.round((Math.min(Number(event.imgIndex) || 0, total) / total) * 75) : 60;
  }
  if (event?.phase === 'assembling') return 95;
  if (event?.phase === 'done') return 100;
  return 3;
}

export function ToolsPage({ active }: Props): React.ReactElement {
  const bridge = useBridge();
  const [tool, setTool] = React.useState<'home' | 'excel' | 'device'>('home');
  const [settingsOpen, setSettingsOpen] = React.useState(false);
  const [providerModels, setProviderModels] = React.useState<readonly import('@/bridge/types').ModelCatalogEntry[]>([]);
  const [providerModelsError, setProviderModelsError] = React.useState('');
  const [providerModelsReload, setProviderModelsReload] = React.useState(0);
  const [providerBusy, setProviderBusy] = React.useState(false);
  const providerBusyRef = React.useRef(false);
  const excelProviderId = bridge.providers?.selected.excel;
  const excelProvider = bridge.providers?.connections.find(provider => provider.id === excelProviderId);
  React.useEffect(() => {
    let alive = true;
    setProviderModels([]);
    setProviderModelsError('');
    if (excelProviderId) void bridge.api.fetchProviderModels({ providerId: excelProviderId }).then(models => {
      if (alive) setProviderModels(models);
    }).catch(error => {
      if (alive) setProviderModelsError(modelCatalogFailureMessage(error));
    });
    return () => { alive = false; };
  }, [bridge.api, excelProviderId, excelProvider?.adapter, excelProvider?.baseUrl, excelProvider?.bearerToken, providerModelsReload]);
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
  const vlmEnabled = excelModel.trim().length > 0;
  const [files, setFiles] = React.useState<ExcelFileRow[]>([]);
  const [running, setRunning] = React.useState(false);
  const [dragging, setDragging] = React.useState(false);
  const [previewFile, setPreviewFile] = React.useState<{ name: string; content: string } | null>(null);
  const [previewLoadingPath, setPreviewLoadingPath] = React.useState('');
  const [choosing, setChoosing] = React.useState(false);
  const [canceling, setCanceling] = React.useState(false);

  const jobIdRef = React.useRef('');
  const runningRef = React.useRef(false);
  const choosingRef = React.useRef(false);
  const cancelingRef = React.useRef(false);
  const selectionEpochRef = React.useRef(0);
  const previewRequestRef = React.useRef(0);
  const mountedRef = React.useRef(true);
  React.useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      previewRequestRef.current++;
      selectionEpochRef.current++;
      jobIdRef.current = '';
    };
  }, []);

  // Live progress subscription (desktop only).
  React.useEffect(() => {
    const off = bridge.api.onExcelProgress(progress => {
      if (!runningRef.current || (progress as { jobId?: string }).jobId !== jobIdRef.current) return;
      const idx = Number(progress.fileIndex) || 0;
      setFiles(prev => prev.map((f, i) => i === idx
        ? { ...f, status: 'running', detail: phaseDetail(progress.event), percent: phasePercent(progress.event) }
        : f));
    });
    return off;
  }, [bridge.api]);

  const setModel = React.useCallback((id: string) => {
    const providerId = bridge.providers?.selected.excel ?? 'none';
    setModelSelections(previous => new Map(previous).set(providerId, id));
    try {
      localStorage.setItem(`xwx.excelModel.${providerId}`, id);
      showToast(id ? '图片识别模型已保存' : '已清除图片识别模型', 'success');
    } catch {
      showToast('无法保存图片识别模型；本次页面暂可使用，重启后可能丢失', 'error');
    }
  }, [bridge.providers?.selected.excel]);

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
      percent: 0,
      outputPath: '',
    }));
    setFiles(initial);
    setPreviewFile(null);
    setPreviewLoadingPath('');
    setCanceling(false);
    setRunning(true);
    try {
      const result = await bridge.api.convertExcelFiles({ providerId: bridge.providers?.selected.excel ?? null, jobId, paths: clean, vlmEnabled, modelId: excelModel });
      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      const results: readonly ExcelMarkdownFileResult[] = Array.isArray(result?.results) ? result.results : [];
      setFiles(prev => prev.map(f => {
        const converted = results.find(r => r.inputPath === f.path);
        if (!converted) return { ...f, status: 'error', detail: result?.canceled ? '已取消' : '未完成', percent: 100 };
        const warnings = converted.warnings ?? [];
        return {
          ...f,
          status: converted.ok ? (warnings.length ? 'warn' : 'ok') : 'error',
          detail: converted.ok ? '已完成' : (converted.error || '转换失败'),
          percent: 100,
          outputPath: converted.outputPath || '',
        };
      }));
    } catch (error) {
      if (!mountedRef.current || jobIdRef.current !== jobId) return;
      const detail = conversionError(error);
      setFiles(prev => prev.map(f => (f.status === 'ok' || f.status === 'warn')
        ? f
        : { ...f, status: 'error', detail, percent: 100 }));
    } finally {
      if (mountedRef.current && jobIdRef.current === jobId) {
        jobIdRef.current = '';
        runningRef.current = false;
        cancelingRef.current = false;
        setRunning(false);
        setCanceling(false);
      }
    }
  }, [bridge.api, bridge.providers?.selected.excel, vlmEnabled, excelModel]);

  // A native picker can remain open while the selected connection changes.
  // Use the committed current selection when its result arrives.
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
      showToast('取消失败，请重试', 'error', undefined, { description: conversionError(error) });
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

  React.useEffect(() => {
    const drop = (event: Event) => {
      if (!active || tool === 'device' || runningRef.current) return;
      const paths = (event as CustomEvent<unknown>).detail;
      if (Array.isArray(paths) && paths.some(path => typeof path === 'string' && /\.(xlsx|csv)$/i.test(path))) { setTool('excel'); setDragging(false); }
      if (Array.isArray(paths)) void startConversion(paths.filter((path): path is string => typeof path === 'string'));
    };
    window.addEventListener('xwxdeck:excel-native-drop', drop);
    return () => window.removeEventListener('xwxdeck:excel-native-drop', drop);
  }, [active, tool, startConversion]);

  const onDrop = React.useCallback((e: React.DragEvent) => {
    e.preventDefault();
    setDragging(false);
    const paths = [...(e.dataTransfer?.files || [])]
      .map(f => bridge.api.getPathForFile?.(f) || '')
      .filter(Boolean);
    if (paths.length) void startConversion(paths);
  }, [bridge.api, startConversion]);

  const finished = files.filter(f => ['ok', 'warn', 'error'].includes(f.status)).length;
  const failed = files.filter(f => f.status === 'error').length;
  const percent = files.length
    ? Math.round(files.reduce((sum, f) => sum + (Number(f.percent) || 0), 0) / files.length)
    : 0;
  const progressTitle = running ? '转换中' : failed ? `${failed} 个失败` : '已完成';
  const excelModels = React.useMemo(
    () => providerModels.filter(model => (
      isUnavailableModel(model) || isNonConversationalModel(model) || model.vision === true || model.inputModalities?.includes('image')
    )),
    [providerModels],
  );

  return (
    <section
      className={`page${active ? ' current' : ''}`}
      id="page-tools"
      aria-label="工具"
      inert={active ? undefined : true}
    >
      <div className="page-inner">
        <div hidden={tool === 'excel'} className={tool === 'home' ? 'tp-home' : undefined}>
          {tool === 'home' && <h1>工具</h1>}
          <div className={tool === 'home' ? 'tp-cards' : undefined}>
            {tool === 'home' && (
              <button type="button" className="tp-card" onClick={() => setTool('excel')}>
                <span className="tp-art" aria-hidden="true"><i className="sheet" /><i className="doc" /></span>
                <span className="tp-card-name">
                  Excel 转 Markdown
                  {running && <span>转换中</span>}
                </span>
              </button>
            )}
            <DeviceConsole active={active} expanded={tool === 'device'} setExpanded={open => setTool(open ? 'device' : 'home')} />
          </div>
        </div>
        <div hidden={tool !== 'excel'}>
        <div id="tool-panel-excel">
          <header className="tp-head">
            <button type="button" className="tp-back" aria-label="返回工具" title="返回工具" onClick={() => setTool('home')}><ChevronLeft /></button>
            <h1>Excel 转 Markdown</h1>
            <div className="tp-head-actions">
              <button className="tp-plain" type="button" id="excelSettingsBtn" aria-expanded={settingsOpen} aria-controls="excelSettings" onClick={() => setSettingsOpen(o => !o)}>
                <Settings2 /> 设置
              </button>
            </div>
          </header>
          <div className="excel-settings" id="excelSettings" data-open={settingsOpen ? 'true' : 'false'}>
            <div className="field-row"><span className="fr-label">模型服务</span><div className="fr-value">
              <ProviderPicker registry={bridge.providers} client="excel" disabled={running || providerBusy} onChange={id => {
                if (providerBusyRef.current) return;
                providerBusyRef.current = true;
                setProviderBusy(true);
                void bridge.api.switchClientProvider({ client: 'excel', providerId: id }).then(providers => bridge.patch({ providers }))
                  .catch(error => showToast(error.message, 'error')).finally(() => { providerBusyRef.current = false; setProviderBusy(false); });
              }} />
            </div></div>
            <div className="field-row">
              <span className="fr-label">识别模型</span>
              <div className="fr-value">
                <ModelPicker
                  value={excelModel}
                  catalog={excelModels}
                  onChange={setModel}
                  allowEmpty
                  dataAttr={{ 'data-excel-model': '' }}
                />
              </div>
            </div>
            {providerModelsError && (
              <p className="excel-settings-error" role="status">
                <span>模型列表加载失败：{providerModelsError}</span>
                <Button variant="ghost" size="sm" type="button" onClick={() => setProviderModelsReload(value => value + 1)}>重试</Button>
              </p>
            )}
          </div>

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
            <div className="excel-progress-head">
              <strong id="excelProgressTitle">{progressTitle}</strong>
              <span className="mono" id="excelProgressCount">{finished} / {files.length}</span>
              <span className="spacer" />
              {running && <Button variant="ghost" size="sm" type="button" id="excelCancelBtn" disabled={canceling} onClick={handleCancel}>{canceling ? '取消中…' : '取消'}</Button>}
              {!running && <Button variant="ghost" size="sm" type="button" id="excelResetBtn" onClick={handleReset}>再转一批</Button>}
            </div>
            <div className="excel-progress" id="excelProgress"><i style={{ width: `${percent}%` }} /></div>
            <div id="excelFileList">
              {files.map((f, i) => (
                <div key={i} className="excel-file" data-status={f.status}>
                  <div className="excel-file-main">
                    <span className="excel-file-name">{f.name}</span>
                    <span className="excel-file-detail">{f.detail}</span>
                  </div>
                  {f.outputPath && (
                    <div className="excel-file-actions">
                      <Button variant="ghost" size="sm" type="button" disabled={previewLoadingPath === f.outputPath} onClick={() => handlePreview(f)}>{previewLoadingPath === f.outputPath ? '读取中…' : '预览'}</Button>
                      <Button variant="ghost" size="sm" type="button" onClick={() => handleOpen(f.outputPath)}>打开位置</Button>
                    </div>
                  )}
                </div>
              ))}
            </div>
            <div className="excel-preview" id="excelPreview" data-open={previewFile ? 'true' : 'false'}>
              <div className="preview-head">
                <h2 id="excelPreviewTitle">{previewFile ? previewFile.name : 'Markdown 预览'}</h2>
                <Button variant="ghost" size="sm" type="button" id="excelPreviewClose" onClick={() => { previewRequestRef.current++; setPreviewLoadingPath(''); setPreviewFile(null); }}>关闭</Button>
              </div>
              <pre id="excelPreviewText">{previewFile?.content ?? ''}</pre>
            </div>
          </div>

          {!isDesktop() && files.length === 0 && (
            <p className="setting-note" style={{ marginLeft: 2, marginTop: 16 }}>浏览器预览模式下不执行真实转换。</p>
          )}
        </div>
        </div>
      </div>
    </section>
  );
}
