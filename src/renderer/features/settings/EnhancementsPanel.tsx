import { Button } from '@/components/ui/button';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import { ChevronRight, Plus } from 'lucide-react';
import { useBridge } from '@/bridge/store';
import { ChoiceSelect, type ChoiceFooterAction } from '@/components/ui/choice-select';
import { HelpLabel, HoverTip } from '@/components/ui/help-label';
import { useConfirm } from '@/components/ui/confirm-dialog';
import { Toggle } from '@/features/shell/Toggle';
import { useRememberedExpansion } from '@/lib/useRememberedExpansion';
import { collectFollowingSiblings, useDisclosureMotion } from '@/lib/motion';
import { openConfiguration, runNoticeAction } from '@/lib/toast';
import { CLIENT_DOWNLOADS, clientCatalogLabel, configuredModelClientRoutes } from '../../../shared/clientDownloads';
import { groupSubscriptionConnections, subscriptionServiceIcon, subscriptionServiceNames, subscriptionPlatformForAccount } from '@/lib/subscriptionServices';
import { isNonConversationalModel, isUnavailableModel } from '../../../shared/modelAvailability';
import { EMPTY_SERVICE_SWITCHING_POLICY, type ServiceSwitchingClient } from '../../../shared/serviceSwitching';
import type { ProviderConnection } from '../../../shared/providers';
import type { ModelCatalogEntry } from '@/bridge/types';
import { ProviderIcon, providerIconKind } from './ProviderIcon';
import { SortableAccounts } from './SortableAccounts';
import { useServiceSwitching } from './useServiceSwitching';
import { useProviderModelDraft } from './useProviderModelDraft';

function name(provider: ProviderConnection): string {
  if (provider.subscriptionAccountId && subscriptionPlatformForAccount(provider.subscriptionAccountId) === 'chatgpt') {
    return provider.subscriptionAccountId.startsWith('official-chatgpt') ? t('ChatGPT 订阅（官方登录）') : t('ChatGPT 订阅（API 授权）');
  }
  return provider.subscriptionAccountId ? t(subscriptionServiceNames[subscriptionPlatformForAccount(provider.subscriptionAccountId)]) : provider.displayName;
}
function serviceKey(provider: ProviderConnection): string {
  if (!provider.subscriptionAccountId) return provider.id;
  const platform = subscriptionPlatformForAccount(provider.subscriptionAccountId);
  return platform === 'chatgpt' ? (provider.subscriptionAccountId.startsWith('official-chatgpt') ? 'chatgpt-official' : 'chatgpt-api') : platform;
}
function ServiceActions({ label, onRemove }: { label: string; onRemove: () => void }) {
  useLanguage();
  const confirm = useConfirm();
  const trigger = React.useRef<HTMLButtonElement>(null);
  const pending = React.useRef(false);
  const remove = async () => {
    if (pending.current) return;
    pending.current = true;
    try {
      if (await confirm({ title: t('移除 {0}？', label), body: t('仅从切换顺序中移除，保留服务配置、模型选择和账号登录'), confirmText: t('移除'), tone: 'danger', returnFocus: trigger })) onRemove();
    } finally { pending.current = false; }
  };
  return <Button ref={trigger} variant="danger-ghost" size="sm" type="button" className="provider-text-action quiet-danger routing-service-remove" aria-label={t('移除 {0}', label)} onClick={() => void remove()}>{t('移除')}</Button>;
}

function ServiceModel({ provider, client }: { provider: ProviderConnection; client: ServiceSwitchingClient }) {
  useLanguage();
  const { api, patch } = useBridge();
  const [catalog, setCatalog] = React.useState<readonly ModelCatalogEntry[]>([]);
  const [catalogError, setCatalogError] = React.useState('');
  const [loading, setLoading] = React.useState(false);
  const loaded = React.useRef(false);
  const catalogVersion = React.useRef(0);
  const mounted = React.useRef(true);
  const [rolesOpen, setRolesOpen] = React.useState(false);
  const { draft, error, saving, save, retry } = useProviderModelDraft(api, provider.id, client, providers => patch({ providers }));
  const rolesRef = React.useRef<HTMLDivElement>(null);
  const rolesVisible = Boolean(error || catalogError || (client === 'claude' && rolesOpen));
  const prepareRoles = useDisclosureMotion(rolesRef, rolesVisible, {
    getSiblings: el => collectFollowingSiblings(el.closest<HTMLElement>('.routing-service-row')),
  });
  React.useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const fetchModels = async () => {
    if (loading || loaded.current) return;
    const version = catalogVersion.current;
    setLoading(true);
    try { const entries = await api.fetchProviderModels({ providerId: provider.id }); if (mounted.current && version === catalogVersion.current) { setCatalog(entries.filter(entry => !isNonConversationalModel(entry) && !isUnavailableModel(entry))); setCatalogError(''); loaded.current = true; } }
    catch (failure) { if (mounted.current && version === catalogVersion.current) setCatalogError(failure instanceof Error ? failure.message : String(failure)); }
    finally { if (mounted.current && version === catalogVersion.current) setLoading(false); }
  };
  React.useEffect(() => { catalogVersion.current++; loaded.current = false; setCatalog([]); setCatalogError(''); setLoading(false); }, [provider.bearerToken]);
  const picker = (role: string, selected: string) => {
    const model = draft[role] ?? selected;
    const items = catalog.map(entry => ({ id: entry.id, label: entry.id }));
    if (model && !items.some(item => item.id === model)) items.unshift({ id: model, label: model });
    return <div className="routing-model" data-missing={!model || undefined}><ChoiceSelect variant="inline" label={`${name(provider)} 的${client === 'claude' ? ` ${role}` : ''}模型`} value={model || null} selectedLabel={model ? <span title={model}>{model}</span> : undefined} placeholder={loading ? t('读取模型…') : t('选择模型')} emptyLabel={loading ? t('读取模型…') : t('暂无可用模型')} items={items} disabled={saving} onOpen={() => void fetchModels()} onChange={id => void save(role, id)} /></div>;
  };
  return <>
    {client === 'codex' ? picker('codex', provider.codexModel) : <div className="routing-model"><Button variant="ghost" size="sm" type="button" className="provider-text-action routing-role-trigger" aria-expanded={rolesOpen} onClick={() => { prepareRoles(); setRolesOpen(!rolesOpen); void fetchModels(); }}>{t('按角色配置')}</Button></div>}
    <div ref={rolesRef} className="routing-model-details" hidden={!rolesVisible}>
      {client === 'claude' && rolesOpen && ['fable', 'opus', 'sonnet', 'haiku'].map(role => <div className="routing-role-row" key={role}><span>{role}</span>{picker(role, provider.claudeModels[role as keyof typeof provider.claudeModels])}</div>)}
      {catalogError && <InlineErrorNotice className="provider-field-error" message={`${t('模型列表读取失败')} ${catalogError}`} source={`enhancements:models:${client}`} errorCode="enhancements_catalog_failed" actionLabel={t('重试')} onAction={() => void fetchModels()} />}
      {error && <InlineErrorNotice className="provider-field-error" message={error} source={`enhancements:save:${client}`} errorCode="enhancements_save_failed" actionLabel={t('重试保存')} onAction={retry} actionDisabled={saving} />}
    </div>
  </>;
}

export function EnhancementsPanel(): React.ReactElement {
  const language = useLanguage();
  const { api, providers, runtime, modelClients } = useBridge();
  const state = useServiceSwitching(api);
  const [moduleOpen, setModuleOpen] = useRememberedExpansion('service-switching');
  const moduleRef = React.useRef<HTMLDivElement>(null);
  const sequenceRef = React.useRef<HTMLDivElement>(null);
  const [client, setClient] = React.useState<ServiceSwitchingClient>('codex');
  const [adding, setAdding] = React.useState(false);
  const clients = configuredModelClientRoutes(modelClients);
  const selectedClient = clients.includes(client) ? client : clients[0];
  React.useEffect(() => {
    if (selectedClient && selectedClient !== client) { setClient(selectedClient); setAdding(false); }
  }, [selectedClient, client]);
  const config = state.policies[selectedClient ?? client] ?? EMPTY_SERVICE_SWITCHING_POLICY;
  const prepareModule = useDisclosureMotion(moduleRef, moduleOpen, {
    getSiblings: el => collectFollowingSiblings(el.closest<HTMLElement>('.group')),
  });
  const prepareSequence = useDisclosureMotion(sequenceRef, config.enabled);
  const connections = providers?.connections ?? [];
  const configuredServices = new Set(config.providerIds.map(id => connections.find(provider => provider.id === id)).filter((provider): provider is ProviderConnection => Boolean(provider)).map(serviceKey));
  const available = groupSubscriptionConnections(connections, undefined, true).filter(provider => !configuredServices.has(serviceKey(provider)));
  const accounts = config.providerIds.map(id => ({ id, label: connections.find(provider => provider.id === id) ? name(connections.find(provider => provider.id === id)!) : t('服务已移除'), email: '', status: 'connected' as const }));
  const addServiceFooter = React.useMemo<readonly ChoiceFooterAction[]>(() => [
    {
      id: 'add-api-service',
      label: t('添加 API 服务'),
      icon: <Plus size={14} aria-hidden="true" />,
      onClick: trigger => openConfiguration(trigger, 'services'),
    },
    {
      id: 'add-subscription-account',
      label: t('登录官方或订阅账号'),
      icon: <Plus size={14} aria-hidden="true" />,
      onClick: trigger => openConfiguration(trigger, 'accounts', null),
    },
  ], [language]);
  const update = (next: typeof config) => { if (selectedClient) state.save(selectedClient, next); };
  return <section className="configuration-detail routing-preview" aria-label={t('增强功能')}>
    <div className="group routing-feature-group">
      <div className="group-label"><button type="button" className="trace-section-trigger" aria-expanded={moduleOpen} aria-controls="routing-feature-content" onClick={() => { prepareModule(); setModuleOpen(!moduleOpen); }}><span className="eyebrow">{t('服务切换')}</span><ChevronRight size={15} className="trace-section-chevron" aria-hidden="true" /></button></div>
      <div ref={moduleRef} id="routing-feature-content" hidden={!moduleOpen}>
        {state.loadError && <InlineErrorNotice className="provider-field-error" message={state.loadError} source="enhancements:load" errorCode="enhancements_load_failed" actionLabel={t('重试')} onAction={() => void state.reload()} />}
        {!selectedClient ? <p className="strategy-order-help">{t('暂无支持服务切换的已配置客户端')} <Button variant="ghost" size="sm" type="button" className="provider-text-action" onClick={event => openConfiguration(event.currentTarget, 'clients')}>{t('客户端管理')}</Button>{api.previewConfigurationImport && <Button variant="ghost" size="sm" type="button" className="provider-text-action" onClick={event => openConfiguration(event.currentTarget, 'import')}>{t('导入配置')}</Button>}</p> : <>
        <div className="field-row routing-client-row"><label htmlFor="routing-client">{t('客户端')}</label><div className="fr-value"><ChoiceSelect id="routing-client" label={t('客户端')} value={selectedClient} items={clients.map(id => ({ id, label: clientCatalogLabel(CLIENT_DOWNLOADS.find(item => item.id === id)!) }))} onChange={id => { setClient(id as ServiceSwitchingClient); setAdding(false); }} /></div></div>
        <div className="field-row routing-switch-row"><label htmlFor="routing-auto-switch">{t('额度用尽时自动切换')}</label><div className="fr-value"><Toggle id="routing-auto-switch" ariaLabel={t('额度用尽时自动切换')} title={t('当前服务额度用尽时，按列表顺序切换到下一个服务商，继续当前对话')} checked={config.enabled} disabled={!state.loaded} onToggle={() => { prepareSequence(); update({ ...config, enabled: !config.enabled }); }} /></div></div>
        {state.errors[selectedClient] && <InlineErrorNotice className="provider-field-error" message={state.errors[selectedClient]} source={`enhancements:routing:${selectedClient}`} errorCode="enhancements_routing_failed" actionLabel={t('重试保存')} onAction={() => state.retry(selectedClient)} />}
        <div ref={sequenceRef} className="routing-sequence" hidden={!config.enabled}>
          <div className="routing-section-heading"><HelpLabel help={t('添加备用服务，沿用模型页保存的模型')}>{t('切换顺序')}</HelpLabel>{available.length ? <Button variant="ghost" size="sm" type="button" className="provider-text-action" onClick={() => setAdding(value => !value)}><Plus size={16} aria-hidden="true" />{t('添加服务')}</Button> : <HoverTip content={t('暂无可添加的备用服务')}><span className="inline-flex"><Button variant="ghost" size="sm" type="button" className="provider-text-action" disabled><Plus size={16} aria-hidden="true" />{t('添加服务')}</Button></span></HoverTip>}</div>
          {adding && <div className="routing-add"><ChoiceSelect label={t('添加服务')} value={null} placeholder={t('选择已添加的服务')} items={available.map(provider => ({ id: provider.id, label: name(provider) }))} footerActions={addServiceFooter} onChange={id => { update({ ...config, providerIds: [...config.providerIds, id] }); setAdding(false); }} /></div>}
          {(() => {
            const runtimeClientId = selectedClient === 'codex' ? 'codex-cli' : 'claude-cli';
            const clientLabel = selectedClient === 'codex' ? 'ChatGPT' : 'Claude';
            const traceOff = runtime?.tracingEnabled === false;
            const clientDisabled = runtime?.clients?.some(row => row.id === runtimeClientId && !row.enabled) === true;
            if (!traceOff && !clientDisabled) return null;
            const hintText = traceOff && clientDisabled
              ? t('开启 Trace 并接入 {0} 后生效', clientLabel)
              : clientDisabled
                ? t('在 Trace 中开启 {0} 后生效', clientLabel)
                : t('开启 Trace 后生效');
            const buttonLabel = traceOff && clientDisabled
              ? t('开启并接入')
              : clientDisabled
                ? t('开启 {0}', clientLabel)
                : t('开启 Trace');
            return <p className="strategy-order-help routing-trace-hint"><span>{hintText}</span><Button variant="ghost" size="sm" type="button" className="provider-text-action" onClick={() => runNoticeAction('start-trace', runtimeClientId)}>{buttonLabel}</Button></p>;
          })()}
          <div className="routing-services"><SortableAccounts accounts={accounts} onOrder={providerIds => update({ ...config, providerIds })}>{(account, handle) => {
            const provider = connections.find(item => item.id === account.id);
            return <div className="routing-service-row">{handle}<ProviderIcon kind={provider?.subscriptionAccountId ? subscriptionServiceIcon(provider.subscriptionAccountId) : providerIconKind(provider?.baseUrl ?? '')} /><span className="routing-service-name" title={account.label}>{account.label}</span>
              {provider ? <ServiceModel key={`${selectedClient}:${provider.id}:${provider.baseUrl}`} provider={provider} client={selectedClient} /> : <span />}
              <ServiceActions label={account.label} onRemove={() => { update({ ...config, providerIds: config.providerIds.filter(id => id !== account.id) }); requestAnimationFrame(() => document.querySelector<HTMLButtonElement>('.routing-section-heading .provider-text-action')?.focus()); }} />
            </div>;
          }}</SortableAccounts></div>
          <span id="subscription-order-help" className="sr-only">{t('拖动调整服务顺序，或聚焦排序把手使用上下方向键')}</span>
        </div>
        </>}
      </div>
    </div>
  </section>;
}
