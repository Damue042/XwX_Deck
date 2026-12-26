import { Button } from '@/components/ui/button';
import * as React from 'react';
import { ArrowUpRight, ChevronDown, Copy, KeyRound } from 'lucide-react';
import { t, getLanguage, useLanguage } from '@/lib/i18n';
import { useBridge } from '@/bridge/store';
import type { GatewayClientRoute, ModelCatalogEntry } from '@/bridge/types';
import type { ChoiceFooterAction } from '@/components/ui/choice-select';
import { ProviderPicker, providerLabel } from './ProviderPicker';
import { ModelPicker, type ModelPickerNote } from './ModelPicker';
import { closeToast, openProviderSettings, showErrorToast, showToast } from '@/lib/toast';
import { CLIENT_DOWNLOADS, clientRestartRequired, type DownloadClientId } from '../../../shared/clientDownloads';
import { CLIENT_GATEWAY_HELP } from '../../../shared/clientGatewaySetup';
import { vscodeModelRequiresTrace } from '../../../shared/codex-protocol-policy';
import { isLocalProvider } from '../../../shared/officialProviders';
import { ClientDownloads } from '../settings/ProviderSetupShortcuts';

export function GatewayClientModels({ client, active }: { client: DownloadClientId; active: boolean }): React.ReactElement {
  useLanguage();
  const bridge = useBridge();
  const [route, setRoute] = React.useState<GatewayClientRoute | null>(null);
  const [provider, setProvider] = React.useState<string | null>(null);
  const [model, setModel] = React.useState('');
  const [catalog, setCatalog] = React.useState<readonly ModelCatalogEntry[]>([]);
  const catalogProvider = React.useRef<string | null>(null);
  const [busy, setBusy] = React.useState(false);
  const saving = React.useRef(false);
  const generation = React.useRef(0);
  const revision = React.useRef(0);
  const routeRead = React.useRef(0);
  const compatibilitySeen = React.useRef('');
  const dirty = React.useRef(false);
  const mounted = React.useRef(true);
  const activeRef = React.useRef(active);
  activeRef.current = active;
  const runtimeRef = React.useRef(bridge.runtime);
  runtimeRef.current = bridge.runtime;
  const desired = React.useRef({ providerId: provider, model });
  const [catalogRetry, retryCatalog] = React.useReducer((value: number) => value + 1, 0);
  const [catalogBusy, setCatalogBusy] = React.useState(false);
  const label = CLIENT_DOWNLOADS.find(item => item.id === client)?.label ?? client;
  React.useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const readRoute = React.useCallback(async (): Promise<void> => {
    if (!bridge.api.getClientRoute || dirty.current || saving.current) return;
    const current = revision.current;
    const request = ++routeRead.current;
    try {
      const value = await bridge.api.getClientRoute(client);
      if (!mounted.current || !activeRef.current || request !== routeRead.current || current !== revision.current || dirty.current) return;
      setRoute(value); setProvider(value.providerId); setModel(value.model || '');
      if (value.compatibilityNotice && compatibilitySeen.current !== value.compatibilityNotice) {
        compatibilitySeen.current = value.compatibilityNotice;
        showToast(t('客户端需要更新'), 'warning', `client-compatibility:${client}`, { description: t(value.compatibilityNotice) });
      }
      desired.current = { providerId: value.providerId, model: value.model || '' };
    } catch (error) {
      if (mounted.current && activeRef.current && request === routeRead.current && current === revision.current) showErrorToast(t('客户端配置读取失败'), error, `client-read:${client}`, {
        actionProps: { children: t('重试'), onClick: () => void readRoute() }
      });
    }
  }, [client, bridge.api]);
  React.useEffect(() => {
    if (active) void readRoute();
    return () => { routeRead.current++; };
  }, [active, readRoute]);
  React.useEffect(() => {
    const current = ++generation.current;
    if (catalogProvider.current !== provider) {
      catalogProvider.current = provider;
      setCatalog([]);
    }
    setCatalogBusy(false);
    if (!active || !provider) return;
    setCatalogBusy(true);
    const isCurrent = () => mounted.current && activeRef.current && current === generation.current;
    // Cached service facts remain usable while discovery runs independently of
    // Trace. A failed refresh never removes that catalog or the saved choice.
    void (async () => {
      const cached = await bridge.api.fetchProviderModels({ providerId: provider });
      if (!isCurrent()) return;
      setCatalog(cached);
      const fresh = await bridge.api.fetchProviderModels({ providerId: provider, refresh: true });
      if (isCurrent()) setCatalog(fresh);
    })().catch(error => {
      if (isCurrent()) showErrorToast(t('模型列表读取失败'), error, `client-catalog:${client}`, {
        actionProps: { children: t('重试'), onClick: retryCatalog }
      });
    }).finally(() => { if (isCurrent()) setCatalogBusy(false); });
    return () => { generation.current++; };
  }, [active, provider, bridge.api, client, catalogRetry]);
  const save = async (providerId: string | null, modelId: string) => {
    if (!providerId || !modelId || !bridge.api.setClientRoute) return;
    const current = revision.current;
    saving.current = true; setBusy(true);
    try {
      const value = await bridge.api.setClientRoute({ client, providerId, model: modelId, configDigest: route?.configDigest ?? '', takeoverConfirmed: true });
      if (!mounted.current || current !== revision.current) return;
      setRoute(value); dirty.current = false;
      setProvider(value.providerId); setModel(value.model);
      desired.current = { providerId: value.providerId, model: value.model };
      // A delayed runtime refresh must not hold the selector or overwrite a newer operation.
      const observedRuntime = runtimeRef.current;
      void bridge.api.getState().then(runtime => {
        if (mounted.current && current === revision.current && runtimeRef.current === observedRuntime) bridge.patch({ runtime });
      }).catch(() => undefined);
      if (activeRef.current) {
        const savedProvider = bridge.providers?.connections.find(item => item.id === providerId);
        const traceOn = runtimeRef.current?.tracingEnabled === true;
        const clientDisabled = runtimeRef.current?.clients?.some(row => row.id === client && !row.enabled) === true;
        const vscodeTraceReason = client === 'vscode'
          ? vscodeModelRequiresTrace(savedProvider, catalog.find(item => item.id === modelId))
          : undefined;
        const traceToastId = `client-trace-prerequisite:${client}`;
        const triggerTraceClient = (startTrace = true) => window.dispatchEvent(new CustomEvent('xwxdeck:trace-action', {
          detail: startTrace ? { enabled: true, clientId: client } : { clientId: client }
        }));
        if (client === 'vscode' && vscodeTraceReason && (!traceOn || clientDisabled)) {
          const title = !traceOn && clientDisabled
            ? t('模型已保存，开启 Trace 并接入 {0} 后可用', label)
            : traceOn && clientDisabled
              ? t('模型已保存，在 Trace 中开启 {0} 后可用', label)
              : t('模型已保存，开启 Trace 后可用');
          const description = traceOn && clientDisabled
            ? t(vscodeTraceReason === 'subscription-authentication'
              ? '此连接需要 Deck 提供认证，请在 Trace 中开启此客户端后使用。'
              : '此模型与客户端使用的协议不同，请在 Trace 中开启此客户端以在本地转换请求。')
            : t(vscodeTraceReason === 'subscription-authentication'
              ? '此连接需要 Deck 提供认证，请开启 Trace 后使用。'
              : '此模型与客户端使用的协议不同，需要开启 Trace 在本地转换请求。');
          const actionLabel = !traceOn && clientDisabled
            ? t('开启并接入')
            : traceOn && clientDisabled
              ? t('开启 {0}', label)
              : t('开启 Trace');
          showToast(title, 'info', traceToastId, {
            description,
            actionProps: { type: 'button', children: actionLabel, onClick: () => triggerTraceClient(true) }
          });
        } else if (clientDisabled) {
          const needsStartTrace = client !== 'vscode' && !traceOn;
          const title = needsStartTrace
            ? t('模型已保存，开启 Trace 并接入 {0} 后可用', label)
            : t('模型已保存，在 Trace 中开启 {0} 后可用', label);
          const description = client === 'vscode'
            ? t('{0} 在 Trace 中已关闭，开启后才会同步到客户端。', label)
            : needsStartTrace
              ? t('{0} 通过本地 Gateway 接入，需要开启 Trace 并在 Trace 中开启此客户端。', label)
              : t('{0} 通过本地 Gateway 接入，请在 Trace 中开启此客户端后使用。', label);
          const actionLabel = needsStartTrace ? t('开启并接入') : t('开启 {0}', label);
          showToast(title, 'info', traceToastId, {
            description,
            actionProps: { type: 'button', children: actionLabel, onClick: () => triggerTraceClient(client !== 'vscode') }
          });
        } else {
          closeToast(traceToastId);
          const needsStartAction = client !== 'vscode' && client !== 'workbuddy' && value.automatic && !traceOn;
          showToast(t(client === 'vscode' ? '模型已同步，可在 Copilot 中选择' : client === 'workbuddy' ? '已保存，请在 WorkBuddy 任务中选择模型' : !value.automatic ? '模型配置已保存，请在客户端连接' : !traceOn ? '已保存，开启 Trace 后生效' : clientRestartRequired(client) ? '已保存，重启客户端后生效' : '模型配置已保存'), 'success', needsStartAction ? traceToastId : undefined, needsStartAction ? {
            actionProps: { type: 'button', children: t('开启 Trace'), onClick: () => triggerTraceClient(true) }
          } : undefined);
        }
      }
    } catch (error) {
      if (mounted.current && activeRef.current) showErrorToast(t('模型配置保存失败'), error, `client-save:${client}`, {
        actionProps: { children: t('重试'), onClick: () => void save(desired.current.providerId, desired.current.model) }
      });
    } finally { if (current === revision.current) { saving.current = false; if (mounted.current) setBusy(false); } }
  };
  const choose = (providerId: string | null, modelId: string) => {
    revision.current++; dirty.current = true;
    desired.current = { providerId, model: modelId };
    setProvider(providerId); setModel(modelId);
    void save(providerId, modelId);
  };
  const copyConnection = async (value: string) => {
    try {
      await bridge.api.copyText(value);
      if (mounted.current && activeRef.current) showToast(t('已复制'), 'success');
    } catch (error) {
      if (mounted.current && activeRef.current) showErrorToast(t('复制连接信息失败'), error, `client-copy:${client}`, {
        actionProps: { children: t('重试'), onClick: () => void copyConnection(value) }
      });
    }
  };
  const importToClient = async () => {
    try {
      await bridge.api.openClientImport?.('cherry-studio');
      if (mounted.current && activeRef.current) showToast(t('请在 Cherry Studio 中确认添加'), 'info');
    } catch (error) {
      if (mounted.current && activeRef.current) showErrorToast(t('导入 Cherry Studio 失败'), error, `client-import:${client}`, {
        actionProps: { children: t('重试'), onClick: () => void importToClient() }
      });
    }
  };
  const selectedProvider = bridge.providers?.connections.find(item => item.id === provider);
  const missingKey = !!selectedProvider && !selectedProvider.subscriptionAccountId && !isLocalProvider(selectedProvider) && typeof selectedProvider.bearerToken === 'string' && !selectedProvider.bearerToken.trim();
  const modelFooter = React.useMemo<readonly ChoiceFooterAction[] | undefined>(() => (
    missingKey && selectedProvider
      ? [{
          id: 'configure-provider-key',
          label: t('去配置密钥'),
          icon: <KeyRound size={14} aria-hidden="true" />,
          onClick: trigger => openProviderSettings(selectedProvider.id, { stayOnPage: true, trigger }),
        }]
      : undefined
  ), [missingKey, selectedProvider, getLanguage()]);
  const modelNote = React.useCallback((id: string): ModelPickerNote | undefined => {
    if (catalog.length && !catalog.some(item => item.id === id)) {
      return { label: t('不在目录'), hint: t('保留已选择的模型') };
    }
    if (client === 'vscode') {
      const reason = vscodeModelRequiresTrace(selectedProvider, catalog.find(item => item.id === id));
      if (reason === 'subscription-authentication') {
        return { label: t('需 Trace'), hint: t('此连接需要 Deck 提供认证，请开启 Trace 后使用。') };
      }
      if (reason === 'protocol-conversion') {
        return { label: t('需 Trace'), hint: t('此模型与客户端使用的协议不同，需要开启 Trace 在本地转换请求。') };
      }
      return undefined;
    }
    return { label: t('需 Trace'), hint: t('此客户端通过本地 Gateway 接入，需要开启 Trace 后使用。') };
  }, [catalog, client, selectedProvider]);
  if (!bridge.api.getClientRoute || !bridge.api.setClientRoute) return <p className="provider-field-error" role="status">{t('客户端配置读取失败')}</p>;
  const gatewayBase = bridge.runtime?.localBaseUrl ? `${bridge.runtime.localBaseUrl}/clients/${client}` : null;
  const base = gatewayBase ? `${gatewayBase}${['gemini-cli', 'antigravity-cli'].includes(client) ? '' : '/v1'}` : null;
  const helpKey = `gateway-help-${client}` as keyof typeof CLIENT_GATEWAY_HELP;
  const help = CLIENT_GATEWAY_HELP[helpKey];
  if (client === 'cursor') return <><div className="field-row"><span className="fr-label">{t('模型连接')}</span><span className="fr-value">{t('Cursor CLI 暂不支持自动接管')}</span></div><ClientDownloads client="cursor" officialOnly /></>;
  return <>
    <div className="field-row">
      <label className="fr-label" title={client === 'vscode' ? t('接入 VS Code 的 Copilot Chat。同步此服务的可用对话模型，在 Copilot 中选择。关闭 Trace 时直连，开启后记录请求。代码补全不在接管范围内。') : undefined}>{t('模型服务')}</label>
      <div className="fr-value" aria-busy={busy}><ProviderPicker registry={bridge.providers} client="codex" clientLabel={label} value={provider} disabled={!route} onChange={id => choose(id, model)} /></div>
    </div>
    <div className="field-row">
      <span className="fr-label">{t('默认模型')}</span>
      <div className="fr-value" aria-busy={busy || catalogBusy}><ModelPicker value={model} catalog={catalog} disabled={!provider} placeholder={!provider ? t('请先选择模型服务') : undefined} emptyLabel={missingKey ? t('当前服务尚未填写密钥') : undefined} footerActions={modelFooter} onChange={id => choose(provider, id)} noteFor={modelNote} onRefresh={provider ? retryCatalog : undefined} refreshing={catalogBusy} fallbackVendor={providerLabel(selectedProvider)} /></div>
    </div>
    {route && !route.automatic && <>
      {client === 'qoder' && <p className="strategy-order-help">{t('这里只保存 XwX Deck 的模型选择，不修改 Qoder 配置。请在 Qoder 中使用 /model → Custom 向导；可用服务、模型和凭据字段以当前账号的向导为准。')}{' '}{t('仅在向导允许时填写下面的 Gateway 信息，不要手动修改 settings.json。')}</p>}
      <details className="setup-card-downloads gateway-client-connection">
      <summary>{t('连接设置')}<ChevronDown aria-hidden="true" /></summary>
      <div className="field-row">
      <span className="fr-label">{t('接入地址')}</span>
      <div className="fr-value"><Button variant="ghost" size="sm" type="button" className="provider-text-action" disabled={!base || !route.providerId} aria-label={t('复制接入地址')} title={base ?? t('开启 Trace 后可连接')} onClick={() => { if (base) void copyConnection(base); }}><span className="mono">{base ?? t('开启 Trace 后可连接')}</span><Copy size={14} /></Button></div>
    </div><div className="field-row">
      <span className="fr-label">{t('接入密钥')}</span>
      <div className="fr-value"><Button variant="ghost" size="sm" type="button" className="provider-text-action" disabled={!base || !route.providerId} aria-label={t('复制接入密钥')} title={t('本地 Gateway 占位密钥，不是服务商 API Key')} onClick={() => void copyConnection('xwx-deck')}><span className="mono">xwx-deck</span><Copy size={14} /></Button></div>
    </div>
      {client === 'cherry-studio' && bridge.api.openClientImport && <div className="field-row">
      <span className="fr-label">{t('一键导入')}</span>
      <div className="fr-value"><Button variant="ghost" size="sm" type="button" className="provider-text-action" disabled={!base || !route.providerId} title={base ? t('在 Cherry Studio 中打开添加服务确认') : t('开启 Trace 后可连接')} onClick={() => void importToClient()}>{t('导入到 Cherry Studio')}<ArrowUpRight size={14} aria-hidden="true" /></Button></div>
    </div>}
      {help && <a className="setup-card-link" href={help} target="_blank" rel="noopener noreferrer" onClick={event => { event.preventDefault(); void bridge.api.openSetupWebsite(helpKey).catch(error => showErrorToast(t('打开官方页面失败'), error)); }}>{t('查看连接说明')}<ArrowUpRight aria-hidden="true" /></a>}
    </details></>}
  </>;
}
