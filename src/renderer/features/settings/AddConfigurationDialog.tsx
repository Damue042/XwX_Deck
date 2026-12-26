import { Button } from '@/components/ui/button';
import { RefreshButton } from '@/components/ui/refresh-button';
import { DialogCloseButton } from '@/components/ui/dialog-close-button';
import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import { Dialog } from '@base-ui/react/dialog';
import { ArrowLeft, FileUp, Plug, Plus, SlidersHorizontal } from 'lucide-react';
import { useBridge } from '@/bridge/store';
import { animateFlipRect, animateSurfaceEnter, captureRect, prefersReducedMotion, useSlidingIndicator, useStableOrder, type RectSnapshot } from '@/lib/motion';
import { useScrollFade } from '@/lib/usePageScroll';
import { groupSubscriptionConnections, subscriptionPlatformForAccount, subscriptionServiceIcon, subscriptionServiceNames } from '@/lib/subscriptionServices';
import { showErrorToast, showToast } from '@/lib/toast';
import { OFFICIAL_PROVIDERS, LISTED_OFFICIAL_PROVIDERS, officialProviderForUrl, type OfficialProviderId } from '../../../shared/officialProviders';
import { ProviderIcon, providerIconKind } from './ProviderIcon';
import type { ProviderConnection } from '../../../shared/providers';
import { SubscriptionAccountsPanel } from './SubscriptionAccountsPanel';
import { EnhancementsPanel } from './EnhancementsPanel';
import { ImportConfigurations } from './ImportConfigurations';
import { ClientChoice } from './ClientChoice';
import { ClientDownloads } from './ProviderSetupShortcuts';
import { useClientInstallations } from '../models/useClientInstallations';
import { ConfigurationDeleteAction } from '@/components/ui/configuration-delete-action';
import { CLIENT_DOWNLOADS, clientCatalogLabel, MODEL_CLIENT_ADDED_EVENT, canonicalModelClient, normalizeModelClients, supportsModelManagement, type DownloadClientId } from '../../../shared/clientDownloads';

type Service = OfficialProviderId | 'custom';
const TABS = ['services', 'accounts', 'saved', 'clients'] as const;
export type ConfigurationTab = typeof TABS[number];

export function AddConfigurationDialog({ open, busy: providerBusy, selected, onOpenChange, onSelect, onBack, editor, editorActions, finalFocus, initialTab = 'services', initialSubscriptionPlatform = null, clientsOnly = false, manageClients = false, onOpenClient, savedConnections: knownConnections, selectedConnectionId, onEditConnection, managementOpen = false, onStartAdding, activeTab, onTabChange, directImport = false, onImported, editorNavigation, draftName, connectionNames = {}, subscriptionEditor }: {
  subscriptionEditor?: React.ReactNode;
  editorActions?: React.ReactNode;
  managementOpen?: boolean;
  onStartAdding?: () => void;
  activeTab?: ConfigurationTab;
  onTabChange?: (tab: ConfigurationTab) => void;
  directImport?: boolean;
  onImported?: (providers: import('../../../shared/providers').ProviderSnapshot, added: readonly string[]) => void;
  draftName?: string;
  connectionNames?: Readonly<Record<string, string>>;
  editorNavigation?: React.ReactNode;
  savedConnections?: readonly ProviderConnection[];
  selectedConnectionId?: string;
  onEditConnection?: (provider: ProviderConnection) => void;
  clientsOnly?: boolean;
  manageClients?: boolean;
  onOpenClient?: (client: DownloadClientId) => void;
  initialTab?: ConfigurationTab;
  initialSubscriptionPlatform?: import('../../../shared/subscriptionAccounts').SubscriptionPlatform | null;
  open: boolean;
  busy: boolean;
  selected: Service | null;
  onOpenChange: (open: boolean) => void;
  onSelect: (id: Service) => void;
  onBack: () => void;
  editor: React.ReactNode;
  finalFocus: React.RefObject<HTMLButtonElement | null>;
}): React.ReactElement {
  useLanguage();
  const savedConnections = knownConnections ?? [];
  const configuredServices = new Set(savedConnections.filter(item => !item.subscriptionAccountId).map(item =>
    OFFICIAL_PROVIDERS.find(preset => 'providerPreset' in preset && preset.providerPreset === item.providerPreset)?.id
      ?? officialProviderForUrl(item.baseUrl)?.id ?? providerIconKind(item.baseUrl)));
  const dialogActions = React.useRef<Dialog.Root.Actions | null>(null);
  const previouslyOpen = React.useRef(open);
  React.useEffect(() => {
    // Keep a short fallback unmount so inactive WebKit windows still release the
    // modal if transitionend never fires, while letting normal closes fade out.
    if (previouslyOpen.current && !open) {
      if (prefersReducedMotion()) {
        dialogActions.current?.unmount();
      } else {
        const timer = window.setTimeout(() => dialogActions.current?.unmount(), 240);
        previouslyOpen.current = open;
        return () => window.clearTimeout(timer);
      }
    }
    previouslyOpen.current = open;
    return undefined;
  }, [open]);
  const { api, modelClients, patch } = useBridge();
  const [enhancementsOpen, setEnhancementsOpen] = React.useState(true);
  const [importOpen, setImportOpen] = React.useState(false);
  const [importBusy, setImportBusy] = React.useState(false);
  const busy = providerBusy || importBusy;
  const [addingClient, setAddingClient] = React.useState(false);
  const clientOperation = React.useRef(false);
  const clientDialogGeneration = React.useRef(0);
  React.useLayoutEffect(() => { if (!open) clientDialogGeneration.current += 1; }, [open]);
  const [catalogTab, setCatalogTab] = React.useState<ConfigurationTab>('services');
  const tab = activeTab ?? catalogTab;
  const importing = (importOpen || directImport) && (tab === 'services' || tab === 'saved') && !clientsOnly;
  const setTab = (next: ConfigurationTab) => { if (onTabChange) onTabChange(next); else setCatalogTab(next); };
  const [client, setClient] = React.useState<DownloadClientId | null>(null);
  const [manualLocations, setManualLocations] = React.useState<Partial<Record<DownloadClientId, string | null>>>({});
  const installation = useClientInstallations(open);
  React.useEffect(() => {
    if (!open || !api.getProviders) return;
    void api.getProviders().then(providers => patch({ providers })).catch(() => undefined);
  }, [open, api, patch]);
  const managedClients = normalizeModelClients(modelClients);
  const clientAdded = client !== null && managedClients.includes(canonicalModelClient(client));
  const manualLocation = client ? manualLocations[client] : undefined;
  const savedLocation = installation.snapshot?.clients.find(item => item.id === client)?.installationLocation;
  const locationChanged = manualLocation !== undefined;
  const hasManualLocation = locationChanged ? !!manualLocation : !!savedLocation;
  const clientInstalled = !!manualLocation || installation.snapshot?.clients.some(item => item.id === (client && (canonicalModelClient(client))) && item.installed) === true;
  const wasOpen = React.useRef(false);
  const initialTabButton = React.useRef<HTMLButtonElement | null>(null);
  const tabsRef = React.useRef<HTMLDivElement | null>(null);
  const tabPillRef = React.useRef<HTMLSpanElement | null>(null);
  const serviceList = React.useRef<HTMLDivElement | null>(null);
  const detailPane = React.useRef<HTMLDivElement | null>(null);
  const clientDetailPane = React.useRef<HTMLDivElement | null>(null);
  const clientDetailBody = React.useRef<HTMLDivElement | null>(null);
  const serviceFlipRects = React.useRef<Map<string, RectSnapshot>>(new Map());
  const clientFlipRects = React.useRef<Map<string, RectSnapshot>>(new Map());
  const lastServiceRef = React.useRef<Service | null>(null);
  const lastClientRef = React.useRef<DownloadClientId | null>(null);
  const returnScroll = React.useRef({ list: 0, detail: 0 });
  const wasManaging = React.useRef(false);

  useSlidingIndicator(tabsRef, tabPillRef, 'button[aria-selected="true"]', tab, {
    axis: 'x',
    deps: [open, clientsOnly, importing],
  });

  const snapshotChoices = (container: HTMLElement | null, attr: string): Map<string, RectSnapshot> => {
    const map = new Map<string, RectSnapshot>();
    if (!container) return map;
    for (const node of container.querySelectorAll<HTMLElement>(`[${attr}]`)) {
      const key = node.getAttribute(attr);
      const r = key ? captureRect(node) : null;
      if (key && r) map.set(key, r);
    }
    return map;
  };
  const animateChoicesFlip = (container: HTMLElement | null, attr: string, before: Map<string, RectSnapshot>, activeKey: string | null) => {
    if (!container || before.size === 0) return;
    for (const node of container.querySelectorAll<HTMLElement>(`[${attr}]`)) {
      const key = node.getAttribute(attr);
      const from = key ? before.get(key) : undefined;
      if (from) animateFlipRect(node, from, { duration: 220, elevateZ: key === activeKey ? '2' : undefined });
    }
    before.clear();
  };

  const selectService = (id: Service) => {
    serviceFlipRects.current = snapshotChoices(serviceList.current, 'data-service');
    lastServiceRef.current = id;
    setEnhancementsOpen(false);
    onSelect(id);
  };
  const backToServices = () => {
    serviceFlipRects.current = snapshotChoices(serviceList.current, 'data-service');
    onBack();
  };
  const selectClient = (id: DownloadClientId) => {
    clientFlipRects.current = snapshotChoices(clientList.current, 'data-client-download');
    lastClientRef.current = id;
    setClient(id);
  };
  const backToClients = () => {
    clientFlipRects.current = snapshotChoices(clientList.current, 'data-client-download');
    setClient(null);
  };
  const startAdding = () => {
    setEnhancementsOpen(false);
    returnScroll.current = { list: serviceList.current?.scrollTop ?? 0, detail: detailPane.current?.scrollTop ?? 0 };
    onStartAdding?.();
  };
  React.useLayoutEffect(() => {
    if (managementOpen && !wasManaging.current) {
      if (serviceList.current) serviceList.current.scrollTop = returnScroll.current.list;
      if (detailPane.current) detailPane.current.scrollTop = returnScroll.current.detail;
    }
    wasManaging.current = managementOpen;
  }, [managementOpen]);
  const importEntry = React.useRef<HTMLButtonElement | null>(null);
  const closeImport = () => {
    if (directImport) { onOpenChange(false); return; }
    setImportOpen(false);
    // The dialog restores focus on the first frame after removing the task.
    requestAnimationFrame(() => requestAnimationFrame(() => importEntry.current?.focus()));
  };
  const clientList = React.useRef<HTMLDivElement | null>(null);
  React.useEffect(() => {
    if (open && selected !== null && (tab === 'services' || tab === 'saved')) serviceList.current?.querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [open, selected, selectedConnectionId, tab]);
  React.useEffect(() => {
    if (open && client !== null) clientList.current?.querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: 'nearest' });
  }, [open, client]);
  React.useEffect(() => {
    if (open && !wasOpen.current) { setCatalogTab(initialTab); setClient(null); setManualLocations({}); setImportOpen(false); setEnhancementsOpen(initialTab === 'saved' && !selectedConnectionId && selected === null); }
    wasOpen.current = open;
  }, [open, initialTab, selectedConnectionId, selected]);
  const preset = OFFICIAL_PROVIDERS.find(item => item.id === selected);
  const saved = savedConnections.find(item => item.id === selectedConnectionId);
  const maintenance = managementOpen && tab === 'saved';
  useScrollFade(serviceList, { axis: 'y', deps: [open, tab, selected, maintenance, savedConnections.length] });
  useScrollFade(clientList, { axis: 'y', deps: [open, tab, client, managedClients.length, installation.snapshot] });
  useScrollFade(clientDetailBody, { axis: 'y', deps: [open, tab, client, installation.error] });
  const savedList = maintenance ? groupSubscriptionConnections(savedConnections, selectedConnectionId) : [];
  const savedChoices = savedList.map(item => <button key={item.id} type="button" className="configuration-choice" data-saved-provider={item.id} aria-pressed={!enhancementsOpen && selectedConnectionId === item.id} disabled={busy} onClick={() => { setEnhancementsOpen(false); onEditConnection?.(item); }}><ProviderIcon kind={item.subscriptionAccountId ? subscriptionServiceIcon(item.subscriptionAccountId) : providerIconKind(item.baseUrl)} /><span>{item.subscriptionAccountId ? t(subscriptionServiceNames[subscriptionPlatformForAccount(item.subscriptionAccountId)]) : connectionNames[item.id]?.trim() || item.displayName}</span></button>);
  const prevServiceSplit = React.useRef(false);
  React.useLayoutEffect(() => {
    const isSplit = selected !== null && !maintenance;
    if (serviceFlipRects.current.size > 0) {
      animateChoicesFlip(serviceList.current, 'data-service', serviceFlipRects.current, selected);
      if (!isSplit && prevServiceSplit.current && lastServiceRef.current) {
        serviceList.current?.querySelector<HTMLButtonElement>(`[data-service="${lastServiceRef.current}"]`)?.focus();
      }
    }
    if (isSplit && detailPane.current) {
      animateSurfaceEnter(detailPane.current, { x: prevServiceSplit.current ? 6 : 10, delay: prevServiceSplit.current ? 0 : 55, duration: 180 });
    }
    prevServiceSplit.current = isSplit;
  }, [selected, maintenance]);

  const prevClientSplit = React.useRef(false);
  React.useLayoutEffect(() => {
    const isSplit = client !== null;
    if (clientFlipRects.current.size > 0) {
      animateChoicesFlip(clientList.current, 'data-client-download', clientFlipRects.current, client);
      if (!isSplit && prevClientSplit.current && lastClientRef.current) {
        clientList.current?.querySelector<HTMLButtonElement>(`[data-client-download="${lastClientRef.current}"]`)?.focus();
      }
    }
    if (isSplit && clientDetailPane.current) {
      animateSurfaceEnter(clientDetailPane.current, { x: prevClientSplit.current ? 6 : 10, delay: prevClientSplit.current ? 0 : 55, duration: 180 });
    }
    prevClientSplit.current = isSplit;
  }, [client]);

  const serviceOrder = useStableOrder(
    LISTED_OFFICIAL_PROVIDERS.map(item => item.id),
    id => Number(!configuredServices.has(id)),
    open && !clientsOnly && !importing && tab === 'services',
  );
  const orderedOfficialProviders = serviceOrder.map(id => LISTED_OFFICIAL_PROVIDERS.find(item => item.id === id)!);
  const services = <>
    {orderedOfficialProviders.map(item => <button key={item.id} type="button" className="configuration-choice" data-service={item.id} data-unconfigured={knownConnections !== undefined && !configuredServices.has(item.id) || undefined} aria-pressed={selected === item.id} disabled={busy} onClick={() => selectService(item.id)}>
      <ProviderIcon kind={item.id} /><span>{t(item.label)}</span>
    </button>)}
    <button type="button" className="configuration-choice" data-service="custom" aria-pressed={selected === 'custom'} disabled={busy} onClick={() => selectService('custom')}><Plug className="provider-brand-icon" aria-hidden="true" /><span>{t("自定义")}</span></button>
    {api.previewConfigurationImport && <button ref={importEntry} type="button" className="configuration-choice configuration-import-entry" disabled={busy} onClick={() => setImportOpen(true)}><FileUp className="provider-brand-icon" aria-hidden="true" /><span>{t('导入配置')}</span></button>}
  </>;
  const clientInfo = CLIENT_DOWNLOADS.find(item => item.id === client);
  const canManage = (id: DownloadClientId) => supportsModelManagement(id) && (!!manualLocations[id] || installation.snapshot?.clients.find(row => row.id === id)?.modelManagement !== false);
  const manageable = (id: DownloadClientId) => canManage(id) || managedClients.includes(canonicalModelClient(id));
  const clientRank = (id: DownloadClientId): number => {
    const canonical = canonicalModelClient(id);
    if (managedClients.includes(canonical)) return 0;
    if (manualLocations[id] || installation.snapshot?.clients.some(row => row.id === canonical && row.installed)) return 1;
    return 2;
  };
  const clientOrder = useStableOrder(
    CLIENT_DOWNLOADS.filter(item => !['codex-cli', 'claude-code', 'cursor-cli'].includes(item.id)).map(item => item.id),
    clientRank,
    open && (clientsOnly || tab === 'clients'),
  );
  const clients = clientOrder.map(id => {
    const item = CLIENT_DOWNLOADS.find(client => client.id === id)!;
    const managed = managedClients.includes(canonicalModelClient(item.id));
    return <ClientChoice key={item.id} client={item} configured={managed} selected={client === item.id} data-client-download={item.id} disabled={addingClient} onClick={() => selectClient(item.id)} />;
  });
  const detail = tab === 'services' || tab === 'saved' ? selected !== null || maintenance : client !== null;
  async function changeClient(remove: boolean) {
    if (client === null || clientOperation.current) return;
    const action = remove ? api.removeModelClient : api.addModelClient;
    if (!action) return;
    clientOperation.current = true;
    setAddingClient(true);
    try {
      const modelClients = remove ? await api.removeModelClient!(client) : manualLocation === undefined ? await api.addModelClient!(client) : await api.addModelClient!(client, manualLocation);
      patch({ modelClients });
      if (remove) { void api.getState().then(runtime => patch({ runtime })).catch(() => undefined); showToast(t('客户端已从 Deck 移除'), 'success'); }
      if (!remove) {
        onOpenChange(false);
        window.dispatchEvent(new CustomEvent(MODEL_CLIENT_ADDED_EVENT, { detail: client }));
      }
    } catch (error) { showErrorToast(remove ? t('移除客户端失败') : t('添加客户端失败'), error); }
    finally { clientOperation.current = false; setAddingClient(false); }
  }
  async function refreshClients() {
    const result = await installation.refresh();
    if (result) showToast(result.available ? t('客户端检测完成') : t('当前无法检测客户端'), result.available ? 'success' : 'warning');
  }
  async function chooseInstallation() {
    if (!client || clientOperation.current || !api.inspectClientInstallation) return;
    const selectedClient = client;
    const generation = clientDialogGeneration.current;
    clientOperation.current = true; setAddingClient(true);
    try {
      const location = await api.chooseDirectory({ kind: 'client' });
      if (!location) return;
      const result = await api.inspectClientInstallation({ client: selectedClient, location });
      if (generation !== clientDialogGeneration.current) return;
      if (!result.installed || !result.modelManagement) throw new Error(t('所选位置不支持此客户端的模型配置'));
      setManualLocations(current => ({ ...current, [selectedClient]: result.location }));
    } catch (error) { if (generation === clientDialogGeneration.current) showErrorToast(t('无法识别客户端安装位置'), error); }
    finally { clientOperation.current = false; setAddingClient(false); }
  }
  return <Dialog.Root open={open} actionsRef={dialogActions} onOpenChange={value => { if (!busy && !clientOperation.current) onOpenChange(value); }}>
    <Dialog.Portal>
      <Dialog.Backdrop className="setup-card-backdrop" />
      <Dialog.Popup className={`configuration-dialog${maintenance ? ' configuration-management-dialog' : ''}${manageClients && (clientsOnly || tab === 'clients') ? ' client-manager-dialog' : ''}`} id="add-configuration-dialog" tabIndex={-1} finalFocus={finalFocus} initialFocus={openType => openType === 'keyboard' ? initialTabButton.current : document.getElementById('add-configuration-dialog')}>
        <header className={`configuration-header${clientsOnly || importing ? '' : ' configuration-header-tabs'}`}>
          <Dialog.Title className={clientsOnly || importing ? undefined : 'sr-only'}>{importing ? t('导入配置') : maintenance ? t('我的配置') : clientsOnly ? manageClients ? t('管理客户端') : t('添加客户端') : t('添加配置')}</Dialog.Title>
          <Dialog.Description className="sr-only">{importing ? t('选择要导入的配置') : clientsOnly ? t('选择客户端、打开官方下载页面或管理模型页的客户端标签。移除保留模型配置。') : t('添加 API 服务、订阅账号或下载客户端。')}</Dialog.Description>
          {!clientsOnly && !importing && <div ref={tabsRef} className="configuration-tabs" role="tablist" aria-label={t("添加配置类型")} onKeyDown={event => {
            if (busy || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
            event.preventDefault();
            const next = event.key === 'Home' ? TABS[0] : event.key === 'End' ? TABS[TABS.length - 1] : TABS[(TABS.indexOf(tab) + (event.key === 'ArrowRight' ? 1 : TABS.length - 1)) % TABS.length];
            setTab(next);
            document.getElementById(`configuration-${next}-tab`)?.focus();
          }}>
            <span ref={tabPillRef} className="sliding-pill" aria-hidden="true" />
            <button ref={tab === 'services' ? initialTabButton : undefined} type="button" role="tab" tabIndex={tab === 'services' ? 0 : -1} id="configuration-services-tab" data-label={t("API 服务")} aria-controls="configuration-services" aria-selected={tab === 'services'} onClick={() => setTab('services')} disabled={busy}>{t("API 服务")}</button>
            <button ref={tab === 'accounts' ? initialTabButton : undefined} type="button" role="tab" tabIndex={tab === 'accounts' ? 0 : -1} id="configuration-accounts-tab" data-label={t("订阅账号")} aria-controls="configuration-accounts" aria-selected={tab === 'accounts'} onClick={() => setTab('accounts')} disabled={busy}>{t("订阅账号")}</button>
            <button ref={tab === 'saved' ? initialTabButton : undefined} type="button" role="tab" tabIndex={tab === 'saved' ? 0 : -1} id="configuration-saved-tab" data-label={t('我的配置')} aria-controls="configuration-saved" aria-selected={tab === 'saved'} onClick={() => setTab('saved')} disabled={busy}>{t('我的配置')}</button>
            <button ref={tab === 'clients' ? initialTabButton : undefined} type="button" role="tab" tabIndex={tab === 'clients' ? 0 : -1} id="configuration-clients-tab" data-label={t("客户端管理")} aria-controls="configuration-clients" aria-selected={tab === 'clients'} onClick={() => setTab('clients')} disabled={busy}>{t("客户端管理")}</button>
          </div>}
          <div className="configuration-header-actions">
            {manageClients && (clientsOnly || tab === 'clients') && <RefreshButton busy={installation.checking} label={installation.checking ? t('正在检测客户端') : t('重新检测')} size={16} disabled={addingClient} onClick={() => void refreshClients()} />}
            <DialogCloseButton ref={clientsOnly || importing ? initialTabButton : undefined} className="configuration-close" aria-label={importing ? t('关闭导入配置') : clientsOnly ? manageClients ? t('关闭管理客户端') : t('关闭添加客户端') : t('关闭添加配置')} disabled={busy || addingClient} />
          </div>
        </header>

        <div id={tab === 'saved' ? 'configuration-saved' : 'configuration-services'} role={importing ? undefined : "tabpanel"} aria-labelledby={importing ? undefined : tab === 'saved' ? "configuration-saved-tab" : "configuration-services-tab"} hidden={clientsOnly || (tab !== 'services' && tab !== 'saved')} >
          {importing ? <ImportConfigurations visible={open} clientDetection={installation} onBack={closeImport} onBusyChange={setImportBusy} onImported={result => { closeImport(); onImported?.(result.providers, result.added); }} /> : <div className={`configuration-content${detail && (tab === 'services' || tab === 'saved') ? ' has-detail' : ''}${maintenance ? ' configuration-maintenance' : ''}`}>
            <div className="configuration-directory">
              {selected !== null && !maintenance && <Button variant="ghost" size="sm" type="button" className="provider-text-action configuration-back" onClick={backToServices} disabled={busy}><ArrowLeft size={15} aria-hidden="true" />{t("全部服务商")}</Button>}
              <div ref={serviceList} className={selected === null && !maintenance ? 'configuration-grid' : 'configuration-list'} aria-label={t(maintenance ? '已保存的配置' : '服务商')}>
                {maintenance ? <><button type="button" className="configuration-choice" aria-pressed={enhancementsOpen} onClick={() => setEnhancementsOpen(true)}><SlidersHorizontal className="provider-brand-icon" aria-hidden="true" /><span>{t("增强功能")}</span></button>{savedChoices}{selected !== null && !selectedConnectionId && <button type="button" className="configuration-choice" aria-pressed="true" disabled={busy} onClick={() => onSelect(selected)}><ProviderIcon kind={selected === 'custom' ? undefined : selected} /><span>{draftName?.trim() || t('名称')}</span></button>}</> : services}
              </div>
              {maintenance ? <div className="configuration-management-actions">
                <button type="button" className="configuration-choice" disabled={busy} onClick={startAdding}><Plus aria-hidden="true" /><span>{t('新增配置')}</span></button>
                {api.previewConfigurationImport && <button ref={importEntry} type="button" className="configuration-choice" disabled={busy} onClick={() => setImportOpen(true)}><FileUp aria-hidden="true" /><span>{t('导入配置')}</span></button>}
              </div> : null}
            </div>
            {maintenance && enhancementsOpen ? <EnhancementsPanel /> : subscriptionEditor ? subscriptionEditor : selected !== null && <div ref={detailPane} className="configuration-detail">
              <div className="configuration-detail-heading">
                <h3><ProviderIcon kind={saved ? providerIconKind(saved.baseUrl) ?? preset?.id : preset?.id} />{draftName?.trim() || saved?.displayName || (preset ? t(preset.label) : t('自定义'))}</h3>
                {editorActions}
              </div>
              {editorNavigation}
              {editor}
            </div>}
            {maintenance && !enhancementsOpen && selected === null && !subscriptionEditor && <div className="configuration-empty">{t("暂无已保存的配置")}</div>}
          </div>}
        </div>
        <div id="configuration-accounts" role="tabpanel" aria-labelledby="configuration-accounts-tab" hidden={clientsOnly || tab !== 'accounts'}><SubscriptionAccountsPanel initialPlatform={initialSubscriptionPlatform} open={open} visible={open && !clientsOnly && tab === 'accounts'} onNavigate={() => onOpenChange(false)} /></div>
        <div id="configuration-clients" role={clientsOnly ? undefined : 'tabpanel'} aria-label={clientsOnly ? t('客户端') : undefined} aria-labelledby={clientsOnly ? undefined : 'configuration-clients-tab'} hidden={!clientsOnly && tab !== 'clients'}>
          <div className={`configuration-content${client !== null ? ' has-detail' : ''}`}>
            <div className="configuration-directory">
              {client !== null && <Button variant="ghost" size="sm" type="button" className="provider-text-action configuration-back" disabled={addingClient} onClick={backToClients}><ArrowLeft size={15} aria-hidden="true" />{t("全部客户端")}</Button>}
              {client === null && installation.error && <p className="configuration-client-error" role="status">{installation.error}</p>}
              <div ref={clientList} className={client === null ? 'configuration-grid' : 'configuration-list'} aria-label={t("客户端")}>{clients}</div>
            </div>
            {client !== null && <div ref={clientDetailPane} className="configuration-detail">
              <div className="configuration-detail-heading"><h3><ProviderIcon kind={clientInfo?.icon} />{clientInfo && clientCatalogLabel(clientInfo)}</h3></div>
              <div ref={clientDetailBody} className="configuration-detail-body">
              <ClientDownloads key={client} client={client} acquisitionAction={supportsModelManagement(client) && api.inspectClientInstallation && !clientInstalled && !clientAdded ? <Button variant="ghost" size="sm" type="button" className="provider-text-action configuration-client-location" disabled={addingClient || busy} onClick={() => void chooseInstallation()}>{t('定位已装目录')}</Button> : undefined} />
              {supportsModelManagement(client) && api.inspectClientInstallation && (clientInstalled || clientAdded) && <div className="configuration-client-location-actions">
                <Button variant="ghost" size="sm" type="button" className="provider-text-action configuration-client-location" disabled={addingClient || busy} onClick={() => void chooseInstallation()}>{t('重新定位目录')}</Button>
                {hasManualLocation && <Button variant="ghost" size="sm" type="button" className="provider-text-action configuration-client-location" disabled={addingClient || busy} onClick={() => setManualLocations(current => ({ ...current, [client]: null }))}>{t('恢复自动检测')}</Button>}
              </div>}
              {!canManage(client) && <p className="configuration-import-status" role="status">{t('暂不支持模型配置')}</p>}
              {installation.error && <p className="configuration-client-error" role="status">{installation.error}</p>}
              </div>
              {manageable(client) && <div className="configuration-client-actions prov-save-bar">
                {manageClients && clientAdded && <ConfigurationDeleteAction label={t('移除客户端')} busyLabel={t('移除中…')} disabled={addingClient || !api.removeModelClient}
                  confirmation={{ title: t('移除客户端「{0}」？', clientInfo && clientCatalogLabel(clientInfo)), body: t('从模型页和 Trace 客户端列表中移除，并停止此客户端的追踪。保留客户端安装和已保存的模型配置。'), confirmText: t('移除') }} onDelete={() => changeClient(true)} />}
                {!manageClients && !clientAdded && <Button variant="outline" type="button" reserveLabel={t('正在检测…')} disabled={installation.checking || addingClient} onClick={() => void refreshClients()}>{installation.checking ? t('正在检测…') : t('重新检测')}</Button>}
                {(canManage(client) || clientAdded && locationChanged) && <Button variant="default" type="button" disabled={addingClient || (!clientAdded && (!api.addModelClient || !clientInstalled || (!manualLocation && installation.checking)))} onClick={() => {
                  if (clientOperation.current) return;
                  if (clientAdded && !locationChanged) {
                    onOpenClient?.(canonicalModelClient(client));
                    onOpenChange(false);
                    window.dispatchEvent(new CustomEvent(MODEL_CLIENT_ADDED_EVENT, { detail: client }));
                  } else void changeClient(false);
                }}>{clientAdded ? locationChanged ? t('保存目录') : t('打开模型页') : t('添加到模型页')}</Button>}
              </div>}
            </div>}
          </div>
        </div>
      </Dialog.Popup>
    </Dialog.Portal>
  </Dialog.Root>;
}
