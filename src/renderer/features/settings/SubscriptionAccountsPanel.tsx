import { Button } from '@/components/ui/button';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import { ChoiceSelect } from '@/components/ui/choice-select';
import { AccountDisclosure, AccountIdentity } from './AccountIdentity';
import { RefreshButton } from '@/components/ui/refresh-button';
import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import { useAccountExpansion } from './useAccountExpansion';
import { Menu } from '@base-ui/react/menu';
import { ArrowLeft, ArrowUpRight, Check, Ellipsis, Plus, X } from 'lucide-react';
import { useBridge } from '@/bridge/store';
import { animateFlipRect, animateSurfaceEnter, captureRect, useStableOrder, type RectSnapshot } from '@/lib/motion';
import { useScrollFade } from '@/lib/usePageScroll';
import { subscriptionPlatformForAccount, subscriptionServiceNames } from '@/lib/subscriptionServices';
import { openDiagnosticFeedback, showErrorToast, showToast } from '@/lib/toast';
import { userErrorMessage } from '@/lib/errors';
import { useConfirm } from '@/components/ui/confirm-dialog';
import type { SubscriptionAccountsSnapshot, SubscriptionPlatform, SubscriptionRoutingGroup, SubscriptionRoutingPolicy } from '../../../shared/subscriptionAccounts';
import { ProviderIcon } from './ProviderIcon';
import { ChatgptAccounts } from './ChatgptAccounts';
import { AccountRoutingControls } from './AccountRoutingControls';
import { SortableAccounts } from './SortableAccounts';
import { useSubscriptionPolicies } from './useSubscriptionPolicies';
import { ConfigurationDeleteAction } from '@/components/ui/configuration-delete-action';
import { useConfigurationRemoval } from './useConfigurationRemoval';
import { removeServiceSwitchingConnections } from './useServiceSwitching';
import { ChatgptQuota, hasAccountQuota } from '../models/ChatgptQuota';

const OPTIONS = [
  { id: 'chatgpt', label: 'ChatGPT', icon: 'chatgpt' },
  { id: 'grok', label: 'Grok', icon: 'grok' },
  { id: 'claude', label: 'Claude', icon: 'claude' },
  { id: 'copilot', label: 'GitHub Copilot', icon: 'copilot' },
  { id: 'cursor', label: 'Cursor', icon: 'cursor' },
  { id: 'kiro', label: 'Kiro', icon: 'kiro' }
] as const;

type KiroLoginMethod = 'enterprise' | 'builderid' | 'portal';
const KIRO_LOGIN_METHODS: readonly { id: KiroLoginMethod; label: string }[] = [
  { id: 'enterprise', label: '企业 SSO（IAM Identity Center）' },
  { id: 'builderid', label: 'AWS Builder ID' },
  { id: 'portal', label: 'Kiro 登录页（Google 或 GitHub）' }
];

const cachedSnapshots = new WeakMap<object, SubscriptionAccountsSnapshot>();

export function SubscriptionAccountsPanel({ visible, open, initialPlatform = null, embedded = false, onNavigate }: { visible: boolean; open: boolean; embedded?: boolean; onNavigate?: () => void; initialPlatform?: SubscriptionPlatform | null }): React.ReactElement {
  useLanguage();
  const bridge = useBridge();
  const confirm = useConfirm();
  const canRemove = useConfigurationRemoval(onNavigate);
  const [platform, setPlatform] = React.useState<SubscriptionPlatform | null>(initialPlatform);
  const [kiroSetupOpen, setKiroSetupOpen] = React.useState(false);
  const listRef = React.useRef<HTMLDivElement | null>(null);
  const detailRef = React.useRef<HTMLDivElement | null>(null);
  const detailContentRef = React.useRef<HTMLDivElement | null>(null);
  const kiroFormRef = React.useRef<HTMLDivElement | null>(null);
  const flipRectsRef = React.useRef<Map<string, RectSnapshot>>(new Map());
  const lastPlatformRef = React.useRef<SubscriptionPlatform | null>(initialPlatform);
  const prevSplitRef = React.useRef(Boolean(initialPlatform));
  const wasOpen = React.useRef(false);
  const wasVisible = React.useRef(visible);
  const lastInitialPlatform = React.useRef(initialPlatform);
  React.useEffect(() => {
    if ((open && !wasOpen.current) || (visible && !wasVisible.current) || (open && initialPlatform !== lastInitialPlatform.current)) {
      setPlatform(initialPlatform); setRenaming(null); setKiroSetupOpen(false);
    }
    wasOpen.current = open;
    wasVisible.current = visible;
    lastInitialPlatform.current = initialPlatform;
  }, [open, visible, initialPlatform]);
  const [renaming, setRenaming] = React.useState<string | null>(null);
  const [label, setLabel] = React.useState('');
  const [kiroMethod, setKiroMethod] = React.useState<KiroLoginMethod>('portal');
  const [kiroStartUrl, setKiroStartUrl] = React.useState('');
  const [kiroRegion, setKiroRegion] = React.useState('us-east-1');
  const kiroTouched = React.useRef({ method: false, startUrl: false, region: false });
  const lock = React.useRef(false);
  const platformInfo = OPTIONS.find(item => item.id === platform)!;
  const [snapshot, setSnapshot] = React.useState<SubscriptionAccountsSnapshot | null>(() => {
    const cached = cachedSnapshots.get(bridge.api);
    return cached ? { ...cached, flow: null } : null;
  });
  React.useEffect(() => { if (snapshot) cachedSnapshots.set(bridge.api, snapshot); }, [bridge.api, snapshot]);
  React.useEffect(() => {
    const detected = snapshot?.kiroDetectedSso;
    if (!detected?.startUrl) return;
    if (!kiroTouched.current.method) setKiroMethod('enterprise');
    if (!kiroTouched.current.startUrl) setKiroStartUrl(detected.startUrl);
    if (!kiroTouched.current.region && detected.region) setKiroRegion(detected.region);
  }, [snapshot?.kiroDetectedSso]);
  const [busy, setBusy] = React.useState(false);
  const [error, setError] = React.useState('');
  const [beginFailure, setBeginFailure] = React.useState<{ group: SubscriptionRoutingGroup; message: string } | null>(null);
  const generation = React.useRef(0);
  const revision = React.useRef(0);
  const connected = React.useRef(new Set<string>());
  const pendingSignIn = React.useRef(new Set<string>());
  const reloginFlows = React.useRef(new Set<string>());
  const waiting = snapshot?.flow?.status === 'waiting' || snapshot?.flow?.status === 'exchanging';
  const acceptSnapshot = React.useCallback((next: SubscriptionAccountsSnapshot) => {
    if (lock.current) return;
    setSnapshot(current => {
      const flow = current?.flow;
      if (flow && (['waiting', 'exchanging'].includes(flow.status) && flow.id !== next.flow?.id || flow.id === next.flow?.id && ['complete', 'failed', 'cancelled'].includes(flow.status) && ['waiting', 'exchanging'].includes(next.flow?.status ?? ''))) return { ...next, flow };
      return next;
    });
  }, []);
  const prefetched = React.useRef(false);
  React.useEffect(() => {
    if (!open) { prefetched.current = false; return; }
    if (embedded || visible || prefetched.current) return;
    prefetched.current = true;
    void bridge.api.getSubscriptionAccounts?.()
      .then(next => acceptSnapshot(next ?? { supported: false, accounts: [] }))
      .catch(() => undefined);
  }, [open, visible, embedded, bridge.api, acceptSnapshot]);
  React.useEffect(() => {
    if (!visible) return;
    const current = ++generation.current;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = async () => {
      let keepPolling = false;
      try {
        const observedRevision = revision.current;
        const next = await bridge.api.getSubscriptionAccounts?.();
        if (generation.current !== current) return;
        if (!lock.current && revision.current === observedRevision) { acceptSnapshot(next ?? { supported: false, accounts: [] }); setError(''); }
        if (next?.flow && ['waiting', 'exchanging'].includes(next.flow.status)) {
          pendingSignIn.current.add(next.flow.id);
          keepPolling = true;
        }
        if (!lock.current && revision.current === observedRevision && next?.flow?.status === 'complete' && next.flow.accountId && !connected.current.has(next.flow.id)) {
          connected.current.add(next.flow.id);
          try {
            const currentProviders = await bridge.api.getProviders();
            const exists = currentProviders.connections.some(provider => provider.subscriptionAccountId === next.flow?.accountId);
            if (!exists || pendingSignIn.current.has(next.flow.id)) {
            const providers = await bridge.api.connectSubscriptionAccount?.(next.flow.accountId);
            if (generation.current !== current) return;
            if (providers) bridge.patch({ providers });
            showToast(t(exists || reloginFlows.current.has(next.flow.id) ? '账号已重新登录' : '订阅账号已添加'), 'success');
            }
          } catch (failure) { connected.current.delete(next.flow.id); throw failure; }
        }
      } catch (failure) { if (generation.current === current) setError(failure instanceof Error ? failure.message : String(failure)); }
      if (generation.current === current && keepPolling) timer = setTimeout(refresh, 1500);
    };
    void refresh();
    return () => { generation.current++; if (timer) clearTimeout(timer); };
  }, [visible, waiting, bridge.api, bridge.patch, acceptSnapshot]);
  const run = async (operation: () => Promise<void>) => {
    if (lock.current) return;
    lock.current = true; revision.current++; setBusy(true); setError('');
    try { await operation(); } catch (failure) { showErrorToast(t('账号操作未完成'), failure); }
    finally { revision.current++; lock.current = false; setBusy(false); }
  };
  const begin = (accountId?: string, group?: SubscriptionRoutingGroup) => void run(async () => {
    if (!platform) return;
    if (!bridge.api.beginSubscriptionSignIn) throw new Error(t('请在桌面应用中添加订阅账号'));
    const target = group ?? platform;
    setBeginFailure(null);
    const extra = target === 'kiro' && !accountId
      ? {
          loginMethod: kiroMethod,
          ...(kiroMethod === 'enterprise' ? { startUrl: kiroStartUrl.trim() } : {}),
          ...(kiroMethod !== 'portal' ? { region: kiroRegion.trim() || 'us-east-1' } : {})
        }
      : {};
    try {
      const next = await bridge.api.beginSubscriptionSignIn({ accountId, platform: target, ...extra });
      if (next.flow) {
        pendingSignIn.current.add(next.flow.id);
        if (accountId) reloginFlows.current.add(next.flow.id);
      }
      if (target === 'kiro') setKiroSetupOpen(false);
      setSnapshot(next);
    } catch (failure) {
      const message = userErrorMessage(failure);
      setBeginFailure({ group: target, message });
      void bridge.api.getSubscriptionAccounts?.().then(next => {
        if (next) setSnapshot(next);
      }).catch(() => undefined);
      throw failure;
    }
  });
  const reopenBrowser = () => void run(async () => {
    if (!bridge.api.reopenSubscriptionSignInBrowser) throw new Error(t('当前版本暂不支持重新打开浏览器'));
    const next = await bridge.api.reopenSubscriptionSignInBrowser();
    setSnapshot(next);
  });
  const copySignInUrl = () => void run(async () => {
    if (!bridge.api.copySubscriptionSignInUrl) throw new Error(t('当前版本暂不支持复制授权链接'));
    await bridge.api.copySubscriptionSignInUrl();
    showToast(t('授权链接已复制'), 'success');
  });
  const connectLocalOfficial = () => void run(async () => {
    if (!bridge.api.connectSubscriptionAccount) throw new Error(t('请在桌面应用中关联账号'));
    const providers = await bridge.api.connectSubscriptionAccount('official-chatgpt');
    bridge.patch({ providers });
    setBeginFailure(null);
    setSnapshot(await bridge.api.getSubscriptionAccounts?.() ?? { accounts: [] });
    showToast(t('已关联现有 ChatGPT 官方登录'), 'success');
  });
  const chooseOfficialCodex = () => void run(async () => {
    if (!bridge.api.chooseOfficialCodexLocation) throw new Error(t('当前版本暂不支持手动选择程序位置'));
    const picked = await bridge.api.chooseOfficialCodexLocation({ mode: 'file' });
    if (!picked) return;
    setBeginFailure(null);
    if (picked.snapshot) setSnapshot(picked.snapshot);
    else setSnapshot(await bridge.api.getSubscriptionAccounts?.() ?? { accounts: [] });
    showToast(t('已保存 Codex 程序位置，请重新添加账号'), 'success');
  });
  const reportAuthFailure = (source: string, message: string, eventId?: string) => {
    onNavigate?.();
    openDiagnosticFeedback({ source, error: message, eventId });
  };
  const accounts = snapshot?.accounts.filter(account => (account.platform ?? 'chatgpt') === platform) ?? [];
  const policies = useSubscriptionPolicies(bridge.api, acceptSnapshot);
  const policy: SubscriptionRoutingPolicy = (platform ? policies.drafts[platform] ?? snapshot?.routing?.[platform] : undefined) ?? { strategy: 'exhaust', fixedAccountId: '', excludedAccountIds: [] };
  const order = policy.accountOrder ?? [];
  const ordered = [...accounts].sort((a, b) => (order.includes(a.id) ? order.indexOf(a.id) : order.length) - (order.includes(b.id) ? order.indexOf(b.id) : order.length));
  const { expandedId, toggleAccount } = useAccountExpansion(platform, ordered);
  const flowHere = (snapshot?.flow?.platform ?? 'chatgpt') === platform;
  // SiWC accounts use the public Responses API, not the Codex WHAM grant.
  // Keep the API tab free of Codex quota probes and unsupported usage controls.
  const supportsUsage = platform !== 'chatgpt';
  const hasQuota = supportsUsage && accounts.some(account => hasAccountQuota(account, true));
  const connectedIds = accounts.filter(account => account.status === 'connected').map(account => account.id).sort().join('|');
  const usageGeneration = React.useRef(0);
  const usageLock = React.useRef<string | null>(null);
  const [usageBusy, setUsageBusy] = React.useState(false);
  const [usageError, setUsageError] = React.useState('');
  const refreshUsage = React.useCallback(async () => {
    if (!visible || !platform || !supportsUsage || !connectedIds || !bridge.api.refreshSubscriptionUsage || usageLock.current === platform) return;
    const ticket = ++usageGeneration.current;
    const observedRevision = revision.current;
    usageLock.current = platform; setUsageBusy(true); setUsageError('');
    try {
      const next = await bridge.api.refreshSubscriptionUsage({ platform });
      if (usageGeneration.current !== ticket) return;
      // Do not replace a more recent account edit or policy selection.
      if (!lock.current && observedRevision === revision.current) setSnapshot(next);
    } catch (failure) {
      if (usageGeneration.current !== ticket) return;
      setUsageError(failure instanceof Error ? failure.message : String(failure));
      void bridge.api.getSubscriptionAccounts?.()
        .then(latest => {
          if (usageGeneration.current === ticket && !lock.current && observedRevision === revision.current && latest) {
            acceptSnapshot(latest);
          }
        })
        .catch(() => undefined);
    } finally {
      if (usageGeneration.current === ticket) { usageLock.current = null; setUsageBusy(false); }
    }
  }, [visible, platform, supportsUsage, connectedIds, bridge.api]);
  React.useEffect(() => {
    usageGeneration.current++; usageLock.current = null; setUsageBusy(false); setUsageError('');
    void refreshUsage();
    const onFocus = () => { void refreshUsage(); };
    if (visible) window.addEventListener('focus', onFocus);
    return () => { usageGeneration.current++; window.removeEventListener('focus', onFocus); };
  }, [visible, refreshUsage]);

  const needsUsageWebsite = !usageBusy && !!connectedIds && (!!usageError || accounts.some(account => account.status === 'connected' && (!hasAccountQuota(account, true) || account.quotaError)));

  const savePolicy = (next: SubscriptionRoutingPolicy) => {
    if (!platform) return;
    const ids = new Set(accounts.map(account => account.id));
    const accountOrder = [...new Set([...(next.accountOrder ?? ordered.map(account => account.id)).filter(id => ids.has(id)), ...ordered.map(account => account.id)])];
    policies.save(platform, { ...next, accountOrder });
  };

  const accountProviders = (ids: readonly string[]) => (bridge.providers?.connections ?? []).filter(p => p.subscriptionAccountId && ids.includes(p.subscriptionAccountId)).map(p => p.id);
  const removeAccounts = async (ids: readonly string[]) => run(async () => {
    if (!bridge.api.removeSubscriptionAccounts) throw new Error(t('请更新桌面应用后移除账号'));
    const removedProviders = accountProviders(ids);
    bridge.patch({ providers: await bridge.api.removeSubscriptionAccounts(ids) });
    removeServiceSwitchingConnections(bridge.api, removedProviders);
    setSnapshot(await bridge.api.getSubscriptionAccounts?.() ?? { accounts: [] });
    showToast(t('已从 Deck 移除，来源登录保持不变'), 'success');
  });
  const removeAccount = async (id: string, name: string) => {
    if (busy || waiting || !await canRemove(accountProviders([id]), [id])) return;
    if (await confirm({ title: t('从 Deck 移除「{0}」？', name), body: t('解除 Deck 与此账号的关联，保留来源客户端的登录状态和历史记录。重新使用时可再次添加或导入。'), confirmText: t('移除账号'), tone: 'danger' })) await removeAccounts([id]);
  };
  const serviceAccountIds = [...new Set([...accounts.map(a => a.id), ...(bridge.providers?.connections ?? []).filter(p => p.subscriptionAccountId && subscriptionPlatformForAccount(p.subscriptionAccountId) === platform).map(p => p.subscriptionAccountId!)])];
  const removeSubscription = serviceAccountIds.length > 0 && bridge.api.removeSubscriptionAccounts && <ConfigurationDeleteAction label={t('移除全部账号')} busyLabel={t('移除中…')} disabled={busy || waiting}
    confirmation={{ title: t('移除订阅「{0}」？', platform ? t(subscriptionServiceNames[platform]) : ''), body: t('从 Deck 移除此订阅的 {0} 个账号关联和连接配置。保留来源客户端的登录状态与历史记录；重新使用时可再次添加或导入。', serviceAccountIds.length), confirmText: t('移除') }}
    beforeConfirm={() => canRemove(accountProviders(serviceAccountIds), serviceAccountIds)} onDelete={() => removeAccounts(serviceAccountIds)} />;

  const snapshotPlatforms = () => {
    const map = new Map<string, RectSnapshot>();
    const container = listRef.current;
    if (!container) return map;
    for (const node of container.querySelectorAll<HTMLElement>('[data-subscription-service]')) {
      const key = node.getAttribute('data-subscription-service');
      const rect = key ? captureRect(node) : null;
      if (key && rect) map.set(key, rect);
    }
    return map;
  };
  const selectPlatform = (id: SubscriptionPlatform) => {
    if (id !== platform) flipRectsRef.current = snapshotPlatforms();
    lastPlatformRef.current = id;
    setRenaming(null);
    setKiroSetupOpen(false);
    setPlatform(id);
    setError('');
    setBeginFailure(null);
  };
  const backToPlatforms = () => {
    flipRectsRef.current = snapshotPlatforms();
    setRenaming(null);
    setKiroSetupOpen(false);
    setPlatform(null);
  };
  React.useLayoutEffect(() => {
    const isSplit = platform !== null;
    if (flipRectsRef.current.size > 0 && listRef.current) {
      for (const node of listRef.current.querySelectorAll<HTMLElement>('[data-subscription-service]')) {
        const key = node.getAttribute('data-subscription-service');
        const from = key ? flipRectsRef.current.get(key) : undefined;
        if (from) animateFlipRect(node, from, { duration: 220, elevateZ: key === platform ? '2' : undefined });
      }
      flipRectsRef.current.clear();
      if (!isSplit && prevSplitRef.current && lastPlatformRef.current) {
        listRef.current.querySelector<HTMLButtonElement>(`[data-subscription-service="${lastPlatformRef.current}"]`)?.focus();
      }
    }
    if (!embedded && isSplit && detailRef.current) {
      animateSurfaceEnter(detailRef.current, { x: prevSplitRef.current ? 6 : 10, delay: prevSplitRef.current ? 0 : 55, duration: 180 });
    }
    prevSplitRef.current = isSplit;
  }, [platform, embedded]);
  React.useEffect(() => {
    if (open && visible && platform !== null) {
      listRef.current?.querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: 'nearest' });
    }
  }, [open, visible, platform]);
  React.useLayoutEffect(() => {
    if (platform === 'kiro' && kiroSetupOpen && kiroFormRef.current) {
      animateSurfaceEnter(kiroFormRef.current, { y: 4, duration: 160 });
      kiroFormRef.current.scrollIntoView({ block: 'nearest' });
    }
  }, [platform, kiroSetupOpen]);
  const isUnconfigured = (id: SubscriptionPlatform): boolean =>
    snapshot !== null && snapshot.supported !== false && !snapshot.accounts.some(
      account => (account.platform ?? 'chatgpt') === id && (account.sourceLogin === undefined ? account.status === 'connected' || !!account.sourceError : account.sourceLogin !== 'unauthenticated')
    );
  const optionOrder = useStableOrder(OPTIONS.map(item => item.id), id => Number(isUnconfigured(id)), visible);
  const orderedOptions = optionOrder.map(id => OPTIONS.find(item => item.id === id)!);
  useScrollFade(listRef, { axis: 'y', deps: [open, visible, platform, snapshot?.accounts.length] });
  useScrollFade(detailContentRef, { axis: 'y', deps: [open, visible, platform, accounts.length, expandedId, kiroSetupOpen, waiting] });

  return <div className={embedded ? 'configuration-detail subscription-accounts' : `configuration-content subscription-workspace${platform ? ' has-detail' : ''}`} aria-busy={busy}>
    {!embedded && <div className="configuration-directory">
      {platform && <Button variant="ghost" size="sm" type="button" className="provider-text-action configuration-back" disabled={busy} onClick={backToPlatforms}><ArrowLeft size={15} aria-hidden="true" />{t("全部订阅")}</Button>}
      <div ref={listRef} className={platform ? 'configuration-list' : 'configuration-grid'} aria-label={t("订阅服务")}>{orderedOptions.map(item => <button className="configuration-choice" type="button" data-subscription-service={item.id} data-unconfigured={isUnconfigured(item.id) || undefined} aria-pressed={platform === item.id} key={item.id} disabled={busy} onClick={() => selectPlatform(item.id)}><ProviderIcon kind={item.icon} /><span>{item.label}</span></button>)}</div>
    </div>}
    {platform && <div ref={detailRef} className={embedded ? 'subscription-accounts-body' : 'configuration-detail subscription-accounts'}>
      {platform === 'chatgpt' ? <><ChatgptAccounts visible={visible && open} snapshot={snapshot} setSnapshot={acceptSnapshot} busy={busy} beginError={beginFailure} clearBeginError={() => setBeginFailure(null)} onConnectLocalOfficial={bridge.api.connectSubscriptionAccount ? connectLocalOfficial : undefined} onChooseCodexLocation={bridge.api.chooseOfficialCodexLocation ? chooseOfficialCodex : undefined} onReopenBrowser={bridge.api.reopenSubscriptionSignInBrowser ? reopenBrowser : undefined} onCopySignInUrl={bridge.api.copySubscriptionSignInUrl ? copySignInUrl : undefined} onReportFailure={reportAuthFailure} removeAction={removeSubscription} onRemoveAccount={bridge.api.removeSubscriptionAccounts ? removeAccount : undefined} begin={(group, id) => begin(id, group)} cancel={() => void run(async () => { setSnapshot(await bridge.api.cancelSubscriptionSignIn?.() ?? null); })} />{error && <p className="provider-field-error" role="alert">{error}<Button variant="ghost" size="sm" type="button" className="provider-text-action" onClick={() => void run(async () => { if (!bridge.api.getSubscriptionAccounts) throw new Error(t('请更新桌面应用')); setSnapshot(await bridge.api.getSubscriptionAccounts()); })}>{t('重试读取')}</Button></p>}</> : <>
      <div ref={detailContentRef} className="subscription-detail-content">
      <div className="configuration-detail-heading"><h3><ProviderIcon kind={platformInfo.icon} />{embedded ? t(subscriptionServiceNames[platform!]) : platformInfo.label}</h3>
        {connectedIds && <div className="configuration-detail-heading-actions">
          <RefreshButton className="provider-menu-trigger" label={t("刷新额度")} busy={usageBusy} disabled={busy || waiting || !bridge.api.refreshSubscriptionUsage} onClick={() => void refreshUsage()} />
        </div>}
      </div>
      <>
        {accounts.length > 0 && <AccountRoutingControls policy={policy} accounts={ordered} disabled={!bridge.api.setSubscriptionRouting} quotaAvailable={hasQuota} onChange={savePolicy} />}
        {policies.errors[platform] && <InlineErrorNotice className="provider-field-error" message={policies.errors[platform]} source={`subscription-${platform}-routing`} errorCode="subscription_routing_save_failed" actionLabel={t('重试保存')} onAction={() => policies.retry(platform)} />}
        {supportsUsage && usageError && <InlineErrorNotice className="provider-field-error" message={usageError} source={`subscription-${platform}-usage`} errorCode="subscription_usage_failed" />}
        {needsUsageWebsite && <div className="subscription-usage-fallback"><a className="setup-card-link subscription-usage-link" href={bridge.api.setupWebsites[`subscription-${platform}-usage`]} target="_blank" rel="noopener noreferrer" onClick={event => {
          event.preventDefault();
          void bridge.api.openSetupWebsite(`subscription-${platform}-usage`).catch(failure => showErrorToast(t('打开用量页面失败'), failure));
        }}>{t("查看套餐用量")}<ArrowUpRight size={14} aria-hidden="true" /></a></div>}
        {accounts.length === 0 && !(waiting && flowHere) && !error && beginFailure?.group !== platform && !(snapshot?.flow?.status === 'failed' && flowHere && snapshot.flow.error) && !kiroSetupOpen && snapshot?.supported !== false && <p className="subscription-empty-hint">{t('尚未添加账号，登录后可在模型页选择「{0}」', t(subscriptionServiceNames[platform]))}</p>}
        <SortableAccounts accounts={ordered} disabled={busy || waiting || !bridge.api.setSubscriptionRouting} onOrder={ids => savePolicy({ ...policy, accountOrder: ids })}>{(account, handle) => {
          const paused = policy.strategy !== 'fixed' && policy.excludedAccountIds.includes(account.id);
          const needsLogin = account.status !== 'connected' || account.routingStatus === '需重新登录';
          const resume = () => savePolicy({ ...policy, excludedAccountIds: policy.excludedAccountIds.filter(id => id !== account.id) });
          return <><div className="chatgpt-account-heading subscription-service-account">{handle}
            {renaming === account.id ? <form className="subscription-rename" onSubmit={event => { event.preventDefault(); void run(async () => {
              if (!bridge.api.renameSubscriptionAccount) throw new Error(t('此版本尚不支持账号改名'));
              bridge.patch({ providers: await bridge.api.renameSubscriptionAccount({ accountId: account.id, label: label.trim() }) });
              setSnapshot(await bridge.api.getSubscriptionAccounts?.() ?? null); setRenaming(null);
            }); }}><input className="txt-input" aria-label={t("账号名称")} value={label} maxLength={80} required autoFocus onChange={event => setLabel(event.target.value)} disabled={busy} onKeyDown={event => { if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); setRenaming(null); } }} /><Button variant="ghost" size="sm" type="submit" className="provider-text-action" aria-label={t("保存账号名称")} disabled={busy || !label.trim()}><Check size={15} /></Button><Button variant="ghost" size="sm" type="button" className="provider-text-action" aria-label={t("取消改名")} onClick={() => setRenaming(null)} disabled={busy}><X size={15} /></Button></form>
              : needsLogin ? <AccountIdentity {...account} /> : <AccountDisclosure account={account} expanded={expandedId === account.id} controls={`quota-${account.id}`} onToggle={() => toggleAccount(account.id)} />}
          {policy.strategy === 'fixed' && <input className="account-selection" type="radio" name={`fixed-${platform}`} aria-label={t("固定使用 {0}", account.label)} checked={policy.fixedAccountId === account.id} disabled={busy || waiting || needsLogin || !bridge.api.setSubscriptionRouting} onChange={() => savePolicy({ ...policy, fixedAccountId: account.id })} />}
          {!needsLogin && (paused || account.routingStatus) && <span className="subscription-account-status">{paused ? t('已暂停') : account.routingStatus}</span>}
          {needsLogin && <Button variant="ghost" size="sm" className="provider-text-action" type="button" disabled={busy || waiting} onClick={() => begin(account.id)}>{t("登录")}</Button>}
          {paused && <Button variant="ghost" size="sm" className="provider-text-action" type="button" disabled={busy || waiting || !bridge.api.setSubscriptionRouting} onClick={resume}>{t("恢复使用")}</Button>}
          {<Menu.Root>
            <Menu.Trigger type="button" className="provider-menu-trigger" aria-label={t("{0} 的更多操作", account.label)} disabled={busy || waiting}><Ellipsis aria-hidden="true" /></Menu.Trigger>
            <Menu.Portal><Menu.Positioner className="conversation-header-menu-positioner" side="bottom" align="end" sideOffset={4}>
              <Menu.Popup className="conversation-header-menu provider-menu">
                <Menu.Item className="conversation-header-menu-item" closeOnClick disabled={!bridge.api.renameSubscriptionAccount} onClick={() => { setRenaming(account.id); setLabel(account.label); }}>{t('重命名 {0}', account.label)}</Menu.Item>
                {bridge.api.beginSubscriptionSignIn && <Menu.Item className="conversation-header-menu-item" closeOnClick onClick={() => begin(account.id)}>{t('重新登录')}</Menu.Item>}
                {account.status === 'connected' && <Menu.Item className="conversation-header-menu-item" data-danger="true" closeOnClick onClick={() => void run(async () => {
            if (!await confirm({ title: t("退出 {0}？", account.label), body: t('此账号将退出。正在进行的回复可能继续；新请求按账号策略选择。'), confirmText: t('退出登录'), tone: 'danger' })) return;
            if (!bridge.api.signOutSubscriptionAccount) throw new Error(t('当前版本不支持退出此账号'));
            const result = await bridge.api.signOutSubscriptionAccount(account.id);
            setSnapshot(await bridge.api.getSubscriptionAccounts?.() ?? null);
            bridge.patch({ runtime: await bridge.api.getState() });
            if (result?.warning) showToast(result.warning, 'info');
            else showToast(t('账号已退出'), 'success');
                })}>{t("退出登录")}</Menu.Item>}
                {bridge.api.removeSubscriptionAccounts && <Menu.Item className="conversation-header-menu-item" data-danger="true" closeOnClick onClick={() => void removeAccount(account.id, account.label).catch(failure => showErrorToast(t('移除账号失败'), failure))}>{t('移除账号')}</Menu.Item>}
              </Menu.Popup>
            </Menu.Positioner></Menu.Portal>
          </Menu.Root>}
        </div>
        {expandedId === account.id && !needsLogin && <div id={`quota-${account.id}`}><ChatgptQuota account={account} summaryFallback loading={usageBusy} active={visible} /></div>}
        </>;
        }}</SortableAccounts>
        {waiting && flowHere && snapshot?.flow?.userCode && <div className="subscription-device-code"><span>{t("授权码")}</span><button type="button" className="inline-editable mono" aria-label={t("复制授权码")} onClick={() => void bridge.api.copyText(snapshot.flow!.userCode!).catch(failure => showErrorToast(t('复制授权码失败'), failure))}>{snapshot.flow.userCode}</button></div>}
        {platform === 'kiro' && kiroSetupOpen && !waiting && <div ref={kiroFormRef} className="kiro-signin-form">
          <div className="chatgpt-policy">
            <span className="chatgpt-policy-label">{t('登录方式')}</span>
            <ChoiceSelect label={t('登录方式')} value={kiroMethod} selectedLabel={t(KIRO_LOGIN_METHODS.find(item => item.id === kiroMethod)!.label)} disabled={busy}
              items={KIRO_LOGIN_METHODS.map(item => ({ id: item.id, label: t(item.label) }))}
              onChange={value => { kiroTouched.current.method = true; setKiroMethod(value as KiroLoginMethod); }} />
          </div>
          {kiroMethod === 'enterprise' && <label className="kiro-signin-field">
            <span>{t('组织 Start URL')}</span>
            <input className="txt-input" type="url" value={kiroStartUrl} placeholder="https://your-org.awsapps.com/start" disabled={busy}
              onChange={event => { kiroTouched.current.startUrl = true; setKiroStartUrl(event.target.value); }} />
          </label>}
          {kiroMethod !== 'portal' && <label className="kiro-signin-field">
            <span>{t('AWS 区域')}</span>
            <input className="txt-input" type="text" value={kiroRegion} placeholder="us-east-1" disabled={busy}
              onChange={event => { kiroTouched.current.region = true; setKiroRegion(event.target.value); }} />
          </label>}
        </div>}
        {error && <InlineErrorNotice className="provider-field-error" message={error} source={`subscription-${platform}`} errorCode="subscription_load_failed" actionLabel={t('重试读取')} onAction={() => void run(async () => { if (!bridge.api.getSubscriptionAccounts) throw new Error(t('请更新桌面应用')); setSnapshot(await bridge.api.getSubscriptionAccounts()); })} />}
        {((beginFailure && beginFailure.group === platform) || (snapshot?.flow?.status === 'failed' && flowHere && snapshot.flow.error)) && <div className="subscription-recovery-box" role="alert">
          <p className="provider-field-error">{beginFailure?.group === platform ? beginFailure.message : snapshot?.flow?.error}</p>
          <div className="subscription-recovery-actions">
            <Button variant="ghost" size="sm" type="button" className="provider-text-action" disabled={busy} onClick={() => begin()}>{t('重试')}</Button>
            <Button variant="ghost" size="sm" type="button" className="provider-text-action" onClick={() => reportAuthFailure(`subscription-${platform}-login`, (beginFailure?.group === platform ? beginFailure.message : snapshot?.flow?.error) ?? '', snapshot?.flow?.eventId)}>{t('反馈此问题')}</Button>
          </div>
        </div>}
      </>
      </div>
      <div className="prov-save-bar">{waiting && flowHere ? <div className="subscription-login-progress" role="status"><span>{snapshot?.flow?.status === 'exchanging' ? t('正在完成账号授权…') : snapshot?.flow?.browserOpenFailed ? t('无法自动打开浏览器，可重新打开或复制授权链接') : t('请在浏览器中完成登录与授权')}</span>{snapshot?.flow?.status === 'waiting' && bridge.api.reopenSubscriptionSignInBrowser && <Button variant="ghost" size="sm" type="button" className="provider-text-action" disabled={busy} onClick={reopenBrowser}>{t('重新打开')}</Button>}{snapshot?.flow?.status === 'waiting' && bridge.api.copySubscriptionSignInUrl && <Button variant="ghost" size="sm" type="button" className="provider-text-action" disabled={busy} onClick={copySignInUrl}>{t('复制链接')}</Button>}<Button variant="outline" type="button" disabled={busy} onClick={() => void run(async () => { setSnapshot(await bridge.api.cancelSubscriptionSignIn?.() ?? null); })}>{t("取消")}</Button></div>
          : platform === 'kiro' && kiroSetupOpen ? <><Button variant="outline" type="button" disabled={busy} onClick={() => setKiroSetupOpen(false)}>{t('取消')}</Button><Button variant="default" type="button" className="subscription-login-button" disabled={busy || waiting || snapshot?.supported === false} onClick={() => begin()}>{t('登录')}</Button></>
          : platform === 'claude' && snapshot?.claudeInstalled === false ? <>{removeSubscription}<Button variant="outline" type="button" className="subscription-login-button" onClick={() => void bridge.api.openSetupWebsite('download-claude-code').catch(failure => showErrorToast(t('打开官方页面失败'), failure))}>{t("安装 Claude Code CLI")}<ArrowUpRight size={14} /></Button></>
          : platform === 'grok' && snapshot?.grokInstalled === false ? <>{removeSubscription}<Button variant="outline" type="button" className="subscription-login-button" onClick={() => void bridge.api.openSetupWebsite('download-grok-build').catch(failure => showErrorToast(t('打开官方页面失败'), failure))}>{t("安装 Grok Build")}<ArrowUpRight size={14} /></Button></>
          : <>{removeSubscription}<Button variant="outline" type="button" className="subscription-login-button" disabled={busy || waiting || snapshot?.supported === false} onClick={() => platform === 'kiro' ? setKiroSetupOpen(true) : begin()}><Plus size={16} aria-hidden="true" />{t('添加账号')}</Button></>}
      </div>
      </>}
    </div>}
  </div>;
}
