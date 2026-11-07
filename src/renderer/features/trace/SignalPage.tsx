import { t, useLanguage } from '@/lib/i18n';
import * as React from 'react';
import type { ClientStateRow, ManagerTraceStats } from '@/bridge/types';
import { useBridge } from '@/bridge/store';
import { TRACE_ACTION_EVENT, clearLifecycleNotice, showLifecycleNotice, showToast } from '@/lib/toast';
import { lifecycleFailure } from '../../../shared/lifecycleNotice';
import { tokenCostPresentation, readoutRange } from '@/lib/format';
import { isConfiguredModelClient, traceClientLabel } from '../../../shared/clientDownloads';
import { Tabs, TabsList, TabsTab } from '@/components/ui/tabs';
import { ParticleField, emitFieldRipple } from './ParticleField';
import { AppearanceButton, AppearanceDrawer, customBackgroundStyle } from './AppearanceDrawer';
import { ReadoutDigits } from './ReadoutDigits';

type PeriodKey = 'total' | 'today' | 'week';

const CHATGPT_RESTART_TOAST_ID = 'chatgpt-restart-recommended';
const CHATGPT_RESTART_DESCRIPTION = '当前对话通常可继续使用；若连接未切换、模型未更新或对话无法继续，再完全退出并重新打开 ChatGPT。';
export const TRACE_TOGGLE_REQUEST_EVENT = 'xwxdeck:toggle-trace-request';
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
  readonly busy: boolean;
}

function ClientToggle({ client, onToggle, variant, busy }: ClientToggleProps): React.ReactElement {
  useLanguage();
  const uiId = client.id === 'claude-cli' ? 'claude' : client.id === 'codex-cli' ? 'codex' : client.id;
  const label = traceClientLabel(client.id, client.label);
  return (
    <button
      type="button"
      className={`src-t${client.enabled ? ' on' : ''}${client.status === 'skipped' ? ' skipped' : ''}`}
      data-client={`${uiId}-${variant}`}
      data-status={client.status}
      aria-pressed={client.enabled}
      aria-label={`${label}：${t(client.statusText)}，${t(client.detail)}`}
      title={t(client.detail || client.statusText || '')}
      disabled={busy}
      aria-busy={busy || undefined}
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
  const [busyClients, setBusyClients] = React.useState<ReadonlySet<string>>(() => new Set());
  const busyClientRef = React.useRef(new Set<string>());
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
    if (!shouldRun) {
      if (statsTimerRef.current) { clearInterval(statsTimerRef.current); statsTimerRef.current = null; }
      return;
    }
    if (!statsTimerRef.current) {
      // Refresh the Token and cost readout while the Trace page is visible.
      statsTimerRef.current = setInterval(() => { void bridge.refreshStats(); }, 3000);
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

  const handleClientToggle = React.useCallback(async (id: string) => {
    if (busyClientRef.current.has(id)) return;
    busyClientRef.current.add(id);
    setBusyClients(current => new Set(current).add(id));
    try {
      const next = await (id === 'claude-cli' || id === 'codex-cli' ? bridge.api.toggleClient(id) : bridge.api.toggleGatewayClient!(id));
      bridge.patch({ runtime: next });
      clearLifecycleNotice();
      if (id === 'codex-cli'
        && next.chatGptRestartRecommended
        && next.clients.some(client => client.id === 'codex-cli' && client.enabled)) {
        showToast(t('ChatGPT 连接已更新'), 'info', CHATGPT_RESTART_TOAST_ID, {
          description: CHATGPT_RESTART_DESCRIPTION,
          timeout: 12_000
        });
      }
    } catch (e) {
      showLifecycleNotice(lifecycleFailure(e, id === 'codex-cli' ? t('ChatGPT 接入') : t('Claude 接入')));
    } finally {
      busyClientRef.current.delete(id);
      setBusyClients(current => {
        const next = new Set(current);
        next.delete(id);
        return next;
      });
    }
  }, [bridge.api, bridge.patch]);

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
                <ClientToggle key={c.id} client={c} onToggle={handleClientToggle} variant="idle" busy={busyClients.has(c.id)} />
              ))}
            </div>
          </div>
        </div>

        {/* Live board */}
        <div className="live-layout" id="liveBoard" inert={!capturing}>
          <div className="signal-top">
            <div className="srcs" role="group" aria-label={t("捕获来源")}>
              {clients.map(c => (
                <ClientToggle key={c.id} client={c} onToggle={handleClientToggle} variant="live" busy={busyClients.has(c.id)} />
              ))}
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
