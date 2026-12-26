import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import { Plus } from 'lucide-react';
import type { ClientStateRow, ManagerTraceStats } from '@/bridge/types';
import { useBridge } from '@/bridge/store';
import { TRACE_ACTION_EVENT, clearLifecycleNotice, closeToast, openConfiguration, showLifecycleNotice, showToast } from '@/lib/toast';
import { lifecycleFailure } from '../../../shared/lifecycleNotice';
import { tokenCostPresentation, readoutRange } from '@/lib/format';
import { clientRestartRequired, isConfiguredModelClient, traceClientLabel } from '../../../shared/clientDownloads';
import { Tabs, TabsList, TabsTab } from '@/components/ui/tabs';
import { ParticleField, emitFieldRipple } from './ParticleField';
import { AppearanceButton, AppearanceDrawer, customBackgroundStyle } from './AppearanceDrawer';
import { ReadoutDigits } from './ReadoutDigits';

type PeriodKey = 'total' | 'today' | 'week';

const CHATGPT_RESTART_TOAST_ID = 'chatgpt-restart-recommended';
const CHATGPT_RESTART_DESCRIPTION = '当前对话通常可继续使用；若连接未切换、模型未更新或对话无法继续，再完全退出并重新打开 ChatGPT。';
export const TRACE_TOGGLE_REQUEST_EVENT = 'xwxdeck:toggle-trace-request';
const rejectedToastId = (id: string) => `client-route-disabled:${id}`;
const runtimeClientId = (client: string) => client === 'codex' ? 'codex-cli' : client === 'claude' ? 'claude-cli' : client;
// The page being left needs this long to fade out before the next one may
// appear, even when the backend answers faster.

interface TokenReadoutProps {
  readonly stats: ManagerTraceStats | null;
  readonly period: PeriodKey;
}

function TokenReadout({ stats, period }: TokenReadoutProps): React.ReactElement {
  useLanguage();
  const [showCost, setShowCost] = React.useState(false);
  const slot = stats?.[period] ?? { tokens: 0, costUsd: 0, costComplete: true };
  const pres = tokenCostPresentation({ showCost, tokens: slot.tokens, costUsd: slot.costUsd });
  const range = readoutRange(pres.value + pres.unit);
  const nothingPriced = showCost && !slot.costComplete && slot.costUsd === 0
    && (slot.knownCostRequests ?? 0) === 0;

  return (
    <div className="hero-readout">
      <div
        className="readout-main"
        id="tokenReadout"
        role="button"
        tabIndex={0}
        aria-label={t("切换 Token 与费用")}
        title={pres.toggleHint}
        onClick={() => setShowCost(c => !c)}
        onKeyDown={e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.currentTarget.click(); } }}
      >
        <div className="readout-eyebrow">
          <span className="readout-label" id="readoutLabel">{pres.label}</span>
        </div>
        <div className="readout-value" id="readoutValue" data-range={range}>
          <ReadoutDigits
            mode={showCost ? 'cost' : 'tokens'}
            text={nothingPriced
              ? '—'
              : pres.unit && pres.unit !== '' && pres.unit !== '$'
                ? `${pres.value}${pres.unit}`
                : pres.unit === '$' ? `$${pres.value}` : String(pres.value)}
          />
        </div>
      </div>
    </div>
  );
}

interface ClientToggleProps {
  readonly client: ClientStateRow;
  readonly onToggle: (id: string) => void;
  readonly variant: 'idle' | 'live';
  /** The user's latest choice while the switch is still running. */
  readonly intent: boolean | undefined;
  readonly rejected: boolean;
}

function ClientToggle({ client, onToggle, variant, intent, rejected }: ClientToggleProps): React.ReactElement {
  useLanguage();
  const uiId = client.id === 'claude-cli' ? 'claude' : client.id === 'codex-cli' ? 'codex' : client.id;
  const label = traceClientLabel(client.id, client.label);
  const enabled = intent ?? client.enabled;
  const pending = intent !== undefined;
  const requested = rejected && !enabled;
  const hint = requested ? t('{0} 仍在请求 Deck，点击接入', label)
    : enabled ? t('关闭后恢复 {0} 的原配置', label)
      : t('开启后 {0} 由 Deck 在 Trace 期间接管', label);
  return (
    <button
      type="button"
      className={`src-t${enabled ? ' on' : ''}${client.status === 'skipped' ? ' skipped' : ''}`}
      data-client={`${uiId}-${variant}`}
      data-label={label}
      data-status={client.status}
      data-requested={requested || undefined}
      data-pending={pending || undefined}
      aria-pressed={enabled}
      aria-label={requested ? `${label}：${hint}` : `${label}：${t(client.statusText)}，${t(client.detail)}`}
      title={hint}
      aria-busy={pending || undefined}
      onClick={() => onToggle(client.id)}
    >
      {label}
    </button>
  );
}

interface Props {
  readonly active: boolean;
}

export function SignalPage({ active }: Props): React.ReactElement {
  useLanguage();
  const bridge = useBridge();
  const [period, setPeriod] = React.useState<PeriodKey>('total');
  const [appearanceOpen, setAppearanceOpen] = React.useState(() => (
    typeof location !== 'undefined' && new URLSearchParams(location.search).get('appearance') === '1'
  ));
  // Latest wanted state per client. The text shows it at once and blinks until the backend matches it.
  const [clientIntents, setClientIntents] = React.useState<ReadonlyMap<string, boolean>>(() => new Map());
  const clientIntentRef = React.useRef(new Map<string, boolean>());
  const runningClientRef = React.useRef(new Set<string>());
  const [rejectedClients, setRejectedClients] = React.useState<ReadonlySet<string>>(() => new Set());
  const runtimeRef = React.useRef(bridge.runtime);
  runtimeRef.current = bridge.runtime;
  const statsTimerRef = React.useRef<ReturnType<typeof setInterval> | null>(null);
  const initialRestartNoticeCheckedRef = React.useRef(false);

  const capturing = bridge.runtime?.tracingEnabled === true;
  const transition = bridge.runtime?.traceTransition;
  const switching = !!transition;
  const clients = (bridge.runtime?.clients ?? []).filter(client => isConfiguredModelClient(bridge.modelClients, client.id));
  const appearance = bridge.runtime?.traceAppearance;
  const skin = appearance?.skin ?? 'classic';

  // The idle/live layout belongs to the Trace page, not to the classic
  // particle skin. Keep this global CSS state updated even when clean or
  // custom skins do not mount ParticleField.
  React.useEffect(() => {
    document.body.dataset.capturing = String(capturing);
  }, [capturing]);

  React.useEffect(() => {
    if (switching) document.body.dataset.traceSwitching = 'true';
    else delete document.body.dataset.traceSwitching;
    return () => { delete document.body.dataset.traceSwitching; };
  }, [switching]);

  React.useEffect(() => {
    if (!bridge.booted || !bridge.runtime || initialRestartNoticeCheckedRef.current) return;
    initialRestartNoticeCheckedRef.current = true;
    if (!bridge.runtime?.chatGptRestartRecommended) return;
    showToast(t('ChatGPT 连接已更新'), 'info', CHATGPT_RESTART_TOAST_ID, {
      description: CHATGPT_RESTART_DESCRIPTION,
      timeout: 12_000
    });
  }, [bridge.booted, bridge.runtime?.chatGptRestartRecommended]);

  const syncTimers = React.useCallback(() => {
    const shouldRun = capturing && !document.hidden && active;
    if (statsTimerRef.current) { clearInterval(statsTimerRef.current); statsTimerRef.current = null; }
    if (shouldRun) {
      // Initial readout when entering Trace; live capture pushes already refresh stats via BridgeProvider.
      void bridge.refreshStats();
    }
  }, [capturing, active, bridge.refreshStats]);

  React.useEffect(() => {
    syncTimers();
    return () => {
      if (statsTimerRef.current) { clearInterval(statsTimerRef.current); statsTimerRef.current = null; }
    };
  }, [syncTimers]);

  React.useEffect(() => {
    const onVis = () => syncTimers();
    document.addEventListener('visibilitychange', onVis);
    return () => document.removeEventListener('visibilitychange', onVis);
  }, [syncTimers]);

  const handleToggle = React.useCallback(() => {
    const desired = transition ? transition === 'stopping' : !capturing;
    window.dispatchEvent(new CustomEvent<boolean>(TRACE_ACTION_EVENT, { detail: desired }));
  }, [capturing, transition]);

  const handleDialClick = React.useCallback((event: React.MouseEvent<HTMLButtonElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    emitFieldRipple(event.detail ? event.clientX : rect.left + rect.width / 2,
      event.detail ? event.clientY : rect.top + rect.height / 2);
    void handleToggle();
  }, [handleToggle]);

  React.useEffect(() => {
    const requestToggle = () => { void handleToggle(); };
    window.addEventListener(TRACE_TOGGLE_REQUEST_EVENT, requestToggle);
    return () => window.removeEventListener(TRACE_TOGGLE_REQUEST_EVENT, requestToggle);
  }, [handleToggle]);

  const handleClientToggle = React.useCallback(async (id: string, wanted?: boolean) => {
    const enabledNow = () => runtimeRef.current?.clients.find(client => client.id === id)?.enabled;
    clientIntentRef.current.set(id, wanted ?? !(clientIntentRef.current.get(id) ?? enabledNow()));
    setClientIntents(new Map(clientIntentRef.current));
    if (runningClientRef.current.has(id)) return;
    runningClientRef.current.add(id);
    try {
      // Clicks during a switch only change the target; this loop keeps going until the backend matches it.
      for (;;) {
        const target = clientIntentRef.current.get(id);
        const beforeRow = runtimeRef.current?.clients.find(client => client.id === id);
        const before = beforeRow?.enabled;
        if (target === undefined || before === target) break;
        const next = await (id === 'claude-cli' || id === 'codex-cli' ? bridge.api.toggleClient(id) : bridge.api.toggleGatewayClient!(id));
        runtimeRef.current = next;
        bridge.patch({ runtime: next });
        clearLifecycleNotice();
        const row = next.clients.find(client => client.id === id);
        if (before && row && !row.enabled && beforeRow?.status === 'taken') {
          const label = traceClientLabel(id, row.label || id);
          showToast(clientRestartRequired(id)
            ? t('{0} 已恢复原配置，重新打开后生效', label)
            : t('{0} 已恢复原配置', label), 'success');
        }
        if (row?.enabled) {
          closeToast(rejectedToastId(id));
          setRejectedClients(current => { const rest = new Set(current); rest.delete(id); return rest; });
        }
        if (id === 'codex-cli'
          && next.chatGptRestartRecommended
          && next.clients.some(client => client.id === 'codex-cli' && client.enabled)) {
          showToast(t('ChatGPT 连接已更新'), 'info', CHATGPT_RESTART_TOAST_ID, {
            description: CHATGPT_RESTART_DESCRIPTION,
            timeout: 12_000
          });
        }
        if (row?.enabled === before) break;
      }
    } catch (e) {
      const action = id === 'codex-cli' ? t('ChatGPT 接入')
        : id === 'claude-cli' ? t('Claude 接入')
          : `${traceClientLabel(id, runtimeRef.current?.clients.find(client => client.id === id)?.label ?? id)} ${t('接入 Trace')}`;
      showLifecycleNotice(lifecycleFailure(e, action));
    } finally {
      runningClientRef.current.delete(id);
      clientIntentRef.current.delete(id);
      setClientIntents(new Map(clientIntentRef.current));
    }
  }, [bridge.api, bridge.patch]);

  React.useEffect(() => bridge.api.onClientRouteDisabled?.(event => {
    const id = runtimeClientId(event.client);
    const label = traceClientLabel(id, event.label);
    if (runtimeRef.current?.clients.find(row => row.id === id)?.enabled !== false) return;
    setRejectedClients(current => current.has(id) ? current : new Set(current).add(id));
    showToast(t('{0} 请求未接入 Trace', label), 'error', rejectedToastId(id), {
      diagnostic: false,
      description: t('{0} 开关已关闭，刚才的请求没有发出。开启后重试；如需直连，请完全退出并重新打开 {0}。', label),
      actionProps: { type: 'button', children: t('开启 {0}', label), onClick: () => {
        if (runtimeRef.current?.clients.find(row => row.id === id)?.enabled === false) void handleClientToggle(id, true);
      } }
    });
  }), [bridge.api, handleClientToggle]);

  React.useEffect(() => {
    if (!rejectedClients.size) return;
    const stale = [...rejectedClients].filter(id => !capturing || bridge.runtime?.clients.find(row => row.id === id)?.enabled !== false);
    if (!stale.length) return;
    for (const id of stale) closeToast(rejectedToastId(id));
    setRejectedClients(current => new Set([...current].filter(id => !stale.includes(id))));
  }, [capturing, bridge.runtime?.clients, rejectedClients]);

  return (
    <section
      className={`page${active ? ' current' : ''}`}
      id="page-signal"
      aria-label="Trace"
      inert={active ? undefined : true}
    >
      <div className="signal-wrap" id="signalWrap">
        <div
          className={`trace-custom-background${skin === 'custom' && appearance?.customImageUrl ? ' visible' : ''}`}
          style={customBackgroundStyle(bridge.runtime)}
          aria-hidden="true"
        />
        {skin === 'classic' ? <ParticleField active={active} scale={96} dotSize={0.7} /> : null}
        {skin === 'custom' && appearance?.customImageUrl ? (
          <div
            id="traceCustomOverlay"
            className="trace-custom-overlay"
            style={{ opacity: (appearance.customImageOverlay ?? 42) / 100 }}
            aria-hidden="true"
          />
        ) : null}
        <div className="signal-fade" aria-hidden="true" />

        <div className="appearance-idle-entry">
          <AppearanceButton id="appearanceTriggerIdle" onClick={() => setAppearanceOpen(true)} />
        </div>

        {/* Idle state */}
        <div className="idle-state" inert={capturing}>
          <button
            type="button"
            className="capture-dial"
            id="captureBtn"
            aria-pressed={capturing}
            aria-label={t(transition === 'starting' ? '关闭 Trace' : '开启 Trace')}
            onClick={handleDialClick}
          >
            <svg viewBox="0 0 30 30" aria-hidden="true">
              <path d="M11.6 8.6 11.6 21.4 22.4 15 Z" fill="currentColor" stroke="currentColor" strokeWidth="2.6" strokeLinejoin="round" />
            </svg>
          </button>
          <div className="idle-sources">
            <div className="srcs" role="group" aria-label={t("捕获来源")}>
              {clients.map(c => (
                <ClientToggle key={c.id} client={c} onToggle={handleClientToggle} variant="idle" intent={clientIntents.get(c.id)} rejected={rejectedClients.has(c.id)} />
              ))}
              {!clients.length && <button type="button" className="src-t src-add-empty" onClick={event => openConfiguration(event.currentTarget, 'clients')}><Plus size={14} aria-hidden="true" />{t('添加客户端')}</button>}
            </div>
          </div>
        </div>

        {/* Live board */}
        <div className="live-layout" id="liveBoard" inert={!capturing}>
          <div className="signal-top">
            <div className="srcs" role="group" aria-label={t("捕获来源")}>
              {clients.map(c => (
                <ClientToggle key={c.id} client={c} onToggle={handleClientToggle} variant="live" intent={clientIntents.get(c.id)} rejected={rejectedClients.has(c.id)} />
              ))}
              {!clients.length && <button type="button" className="src-t src-add-empty" onClick={event => openConfiguration(event.currentTarget, 'clients')}><Plus size={14} aria-hidden="true" />{t('添加客户端')}</button>}
            </div>
            <div className="signal-top-right">
              <AppearanceButton id="appearanceTriggerLive" onClick={() => setAppearanceOpen(true)} />
              <Tabs value={period} onValueChange={v => setPeriod(v as PeriodKey)}>
                <TabsList aria-label={t("统计周期")}>
                  {(['total', 'today', 'week'] as PeriodKey[]).map(p => (
                    <TabsTab key={p} value={p} data-period={p}>
                      {p === 'total' ? t('总计') : p === 'today' ? t('今日') : t('本周')}
                    </TabsTab>
                  ))}
                </TabsList>
              </Tabs>
              <button
                type="button"
                className="stop-dial"
                id="stopCaptureBtn"
                aria-label={t(transition === 'stopping' ? '开启 Trace' : '关闭 Trace')}
                title={capturing && !transition ? t('关闭 Trace 后，客户端恢复原配置') : undefined}
                onClick={handleDialClick}
              />
            </div>
          </div>

          <TokenReadout stats={bridge.traceStats} period={period} />

        </div>

        <AppearanceDrawer open={appearanceOpen} onOpenChange={setAppearanceOpen} />
      </div>
    </section>
  );
}
