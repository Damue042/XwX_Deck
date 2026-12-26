import * as React from 'react';
import {
  Bot,
  Camera,
  House,
  Keyboard,
  LoaderCircle,
  Minimize2,
  Pin,
  PinOff,
  WifiOff,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { applyTheme, type Theme } from '@/lib/theme';
import {
  computeFitScreenSize,
  resolveDeviceFrame,
  type DeviceDisplayMetrics,
} from './deviceFrame';
import { DevicePhoneFrame } from './DevicePhoneFrame';
import {
  deviceFingerDistance,
  parseIosMajor,
  pointerToDevicePoint,
  sameAgentTask,
  startDeviceVideoStream,
  type DeviceActiveTouch as ActiveTouch,
  type DeviceAgentTask as AgentTask,
  type DevicePoint as Point,
  type DeviceTouchCue as TouchCue,
} from './deviceStream';

interface FloatDevice {
  id: string;
  platform: string;
  osFamily?: string;
  harmonyOs?: string;
  name: string;
  model: string;
  productType?: string;
  brand?: string;
  os: string;
  connection: string;
}

interface FloatContext {
  device: FloatDevice;
  displayName: string;
  relay: string;
  alwaysOnTop: boolean;
  aspect: number;
  theme?: Theme;
}

interface NativeTauri {
  core: { invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> };
  event: { listen<T>(name: string, listener: (event: { payload: T }) => void): Promise<() => void> };
}

function getNative(): NativeTauri | undefined {
  return (window as unknown as { __TAURI__?: NativeTauri }).__TAURI__;
}

function deviceRpc<T = unknown>(op: string, data?: Record<string, unknown>): Promise<T> {
  const native = getNative();
  if (!native) return Promise.reject(new Error('原生桥接不可用'));
  return native.core.invoke<T>('pilot_rpc', {
    method: 'deviceConsole',
    args: data === undefined ? [op] : [op, data],
  });
}

const isWindows = () => typeof navigator !== 'undefined' && navigator.platform.startsWith('Win');
let floatCueId = 0;

export function DeviceFloatWindow(): React.ReactElement {
  const [ctx, setCtx] = React.useState<FloatContext | null>(null);
  const [loadError, setLoadError] = React.useState('');
  const [pinned, setPinned] = React.useState(true);
  const [link, setLink] = React.useState<'connecting' | 'live' | 'failed'>('connecting');
  const [linkNote, setLinkNote] = React.useState('');
  const [hasFrame, setHasFrame] = React.useState(false);
  const [control, setControl] = React.useState(false);
  const [frameSize, setFrameSize] = React.useState<{ width: number; height: number }>({ width: 0, height: 0 });
  const [displayMetrics, setDisplayMetrics] = React.useState<DeviceDisplayMetrics | null>(null);
  const [viewport, setViewport] = React.useState<{ width: number; height: number }>({
    width: typeof window !== 'undefined' ? window.innerWidth : 340,
    height: typeof window !== 'undefined' ? window.innerHeight - 64 : 600,
  });
  const [inputOpen, setInputOpen] = React.useState(false);
  const [text, setText] = React.useState('');
  const [sending, setSending] = React.useState(false);
  const [notice, setNotice] = React.useState('');
  const [agent, setAgent] = React.useState<AgentTask | null>(null);
  const [answering, setAnswering] = React.useState(false);
  const [activeTouch, setActiveTouch] = React.useState<ActiveTouch | null>(null);
  const [touchCues, setTouchCues] = React.useState<TouchCue[]>([]);
  const [streamEpoch, reconnectStream] = React.useReducer((v: number) => v + 1, 0);

  const viewportRef = React.useRef<HTMLDivElement>(null);
  const canvasRef = React.useRef<HTMLCanvasElement>(null);
  const dockRef = React.useRef<HTMLDivElement>(null);
  const holdTimerRef = React.useRef(0);
  const cueTimersRef = React.useRef<Set<number>>(new Set());
  const noticeTimerRef = React.useRef(0);
  const actionQueueRef = React.useRef(Promise.resolve());
  const prevLandscapeRef = React.useRef<boolean | null>(null);
  const fingerRef = React.useRef<{ id: number; from: Point; last: Point; t: number; moved: boolean; holdMs: number; zoom: boolean } | null>(null);
  const secondFingerRef = React.useRef<{ id: number; last: Point; distance: number; center: Point } | null>(null);

  const flashNotice = React.useCallback((msg: string) => {
    setNotice(msg);
    window.clearTimeout(noticeTimerRef.current);
    noticeTimerRef.current = window.setTimeout(() => setNotice(''), 2200);
  }, []);

  // 读取悬浮窗上下文并监听主窗切换设备或切换主题。
  React.useEffect(() => {
    let disposed = false;
    const applyCtx = (next: FloatContext | null) => {
      if (disposed || !next) return;
      if (next.theme) applyTheme(next.theme);
      setCtx(next);
      setPinned(Boolean(next.alwaysOnTop));
      setLoadError('');
      setHasFrame(false);
      setDisplayMetrics(null);
      prevLandscapeRef.current = next.aspect > 1;
    };
    void deviceRpc<FloatContext | null>('floatContext')
      .then((res) => {
        if (!disposed && !res) setLoadError('未找到关联的真机连接');
        else applyCtx(res);
      })
      .catch((err) => {
        if (!disposed) setLoadError(err instanceof Error ? err.message : String(err));
      });
    const native = getNative();
    const unsubs: Array<Promise<() => void>> = [];
    if (native) {
      unsubs.push(
        native.event.listen<FloatContext>('xwxdeck-device-float-context', (ev) => applyCtx(ev.payload)),
      );
      unsubs.push(
        native.event.listen<{ theme?: Theme }>('pilot-state', (ev) => {
          if (ev.payload?.theme) applyTheme(ev.payload.theme);
        }),
      );
    }
    return () => {
      disposed = true;
      unsubs.forEach((p) => void p.then((fn) => fn()));
    };
  }, []);

  // 跟踪视口大小，使手机画面随时贴合原生悬浮窗尺寸。
  React.useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    const update = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setViewport({ width: rect.width, height: rect.height });
      }
    };
    update();
    if (typeof ResizeObserver === 'undefined') {
      window.addEventListener('resize', update);
      return () => window.removeEventListener('resize', update);
    }
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 清理定时器
  React.useEffect(() => () => {
    window.clearTimeout(holdTimerRef.current);
    window.clearTimeout(noticeTimerRef.current);
    cueTimersRef.current.forEach((t) => window.clearTimeout(t));
    cueTimersRef.current.clear();
  }, []);

  // 点击外部或按 Esc 关闭文本输入浮层
  React.useEffect(() => {
    if (!inputOpen) return;
    const onPointerDown = (e: Event) => {
      const target = e.target as Node | null;
      if (target && dockRef.current?.contains(target)) return;
      setInputOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        setInputOpen(false);
      }
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    document.addEventListener('keydown', onKeyDown, true);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true);
      document.removeEventListener('keydown', onKeyDown, true);
    };
  }, [inputOpen]);

  const device = ctx?.device;
  const deviceId = device?.id || '';
  const platform = device?.platform === 'harmony' ? 'harmony' : device?.platform === 'android' ? 'android' : 'ios';
  const relay = ctx?.relay || '';
  const winCoreDirect = platform === 'ios' && isWindows();
  const winVideo = winCoreDirect && parseIosMajor(device?.os) >= 27;

  // 查询 Android / 鸿蒙真机真实圆角（每次分辨率变化时自动刷新，兼容折叠屏展开/折叠）。
  React.useEffect(() => {
    if (!deviceId || (platform !== 'android' && platform !== 'harmony')) {
      setDisplayMetrics(null);
      return;
    }
    let disposed = false;
    void deviceRpc<DeviceDisplayMetrics | null>('displayMetrics', { device: deviceId, platform })
      .then((metrics) => {
        if (!disposed) setDisplayMetrics(metrics ?? null);
      })
      .catch(() => {});
    return () => { disposed = true; };
  }, [deviceId, platform, frameSize.width, frameSize.height]);

  // 监控 AI 占用与审批状态；窗口隐藏时暂停轮询，恢复可见时立即刷新。
  React.useEffect(() => {
    if (!deviceId) return;
    let closed = false;
    let timer = 0;
    const isHidden = () => document.visibilityState === 'hidden';
    const schedule = () => {
      if (closed || isHidden()) return;
      timer = window.setTimeout(() => void poll(), 1200);
    };
    const poll = async () => {
      if (closed || isHidden()) return;
      try {
        const task = await deviceRpc<AgentTask | null>('clientTask', { device: deviceId });
        const next = task && task.device === deviceId && task.agent !== 'XwX Deck' ? task : null;
        if (!closed) setAgent((prev) => (sameAgentTask(prev, next) ? prev : next));
      } catch {
        // 忽略偶发轮询失败
      } finally {
        schedule();
      }
    };
    const onVisibility = () => {
      window.clearTimeout(timer);
      timer = 0;
      if (!isHidden()) void poll();
    };
    document.addEventListener('visibilitychange', onVisibility);
    if (!isHidden()) void poll();
    return () => {
      closed = true;
      window.clearTimeout(timer);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [deviceId]);

  // WebSocket 实时画面流
  React.useEffect(() => {
    if (!relay || !deviceId) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    return startDeviceVideoStream({
      canvas,
      relay,
      deviceId,
      preferVideo: winVideo,
      onConnecting: () => {
        setControl(false);
        setLink('connecting');
        setLinkNote('');
      },
      onLive: () => {
        setHasFrame(true);
        setControl(true);
        setLink('live');
        setLinkNote('');
      },
      onFrameSize: (width, height) => {
        setFrameSize({ width, height });
        const nowLandscape = width > height;
        if (prevLandscapeRef.current !== null && prevLandscapeRef.current !== nowLandscape) {
          void deviceRpc('floatResize', { aspect: width / height }).catch(() => {});
        }
        prevLandscapeRef.current = nowLandscape;
      },
      onServerReason: (reason, raw) => {
        setLinkNote(reason || raw);
        setLink('failed');
      },
      onDecodeError: (error) => {
        setLink('failed');
        setControl(false);
        setLinkNote(error instanceof Error ? error.message : String(error));
      },
      onDisconnected: () => {
        setControl(false);
        setLink('failed');
      },
      onCleanup: () => {
        setControl(false);
      },
    });
  }, [relay, deviceId, winVideo, streamEpoch]);

  const scheduleCueRemoval = React.useCallback((id: number, ms: number) => {
    const timer = window.setTimeout(() => {
      cueTimersRef.current.delete(timer);
      setTouchCues((prev) => prev.filter((item) => item.id !== id));
    }, ms);
    cueTimersRef.current.add(timer);
  }, []);

  const pushCue = React.useCallback((cue: Omit<TouchCue, 'id'>) => {
    const id = ++floatCueId;
    setTouchCues((prev) => [...prev.slice(-7), { ...cue, id }]);
    if (cue.status !== 'pending') scheduleCueRemoval(id, cue.status === 'failed' ? 680 : 380);
    return id;
  }, [scheduleCueRemoval]);

  const settleCue = React.useCallback((id: number, status: 'done' | 'failed') => {
    setTouchCues((prev) => prev.map((item) => (item.id === id ? { ...item, status } : item)));
    scheduleCueRemoval(id, status === 'failed' ? 680 : 320);
  }, [scheduleCueRemoval]);

  const sendAction = (action: Record<string, unknown>) => {
    const opName = platform === 'harmony' ? 'harmonyAction' : platform === 'android' ? 'androidAction' : 'iosAction';
    const run = actionQueueRef.current.then(async () => {
      const receipt = await deviceRpc<{ ok: boolean; error?: string }>(opName, {
        ...action,
        source: 'manual',
        device: deviceId,
      });
      if (!receipt?.ok) throw new Error(receipt?.error || '操作失败');
    });
    actionQueueRef.current = run.catch(() => {});
    return run;
  };

  const blocked = !control || (!!agent && agent.ask?.kind !== 'handoff');
  const at = pointerToDevicePoint;
  const fingerDistance = deviceFingerDistance;
  const lift = (p?: Point) => {
    const f = fingerRef.current;
    fingerRef.current = null;
    window.clearTimeout(holdTimerRef.current);
    holdTimerRef.current = 0;
    setActiveTouch(null);
    if (!f || !p) return;
    const duration = (performance.now() - f.t) / 1000;
    const swipe = Math.hypot(p.x - f.from.x, p.y - f.from.y) > 0.02;
    if (f.zoom) {
      if (swipe) {
        void sendAction({ op: 'zoom', ...f.from, scale: 2 ** ((f.from.y - p.y) * 3) }).catch((e) =>
          flashNotice(e instanceof Error ? e.message : String(e)),
        );
      }
      return;
    }
    const kind = swipe ? 'swipe' : duration > 0.55 ? 'hold' : 'tap';
    const drag = winCoreDirect && swipe && f.holdMs >= 550;
    const id = pushCue({ from: f.from, to: swipe ? p : undefined, kind, status: 'pending' });
    void sendAction({
      op: drag ? 'drag' : kind,
      ...f.from,
      endX: p.x,
      endY: p.y,
      duration: drag ? Math.max(0.05, duration - f.holdMs / 1000) : duration,
      ...(drag ? { holdMs: f.holdMs } : {}),
    })
      .then(() => settleCue(id, 'done'))
      .catch((e) => {
        settleCue(id, 'failed');
        flashNotice(e instanceof Error ? e.message : String(e));
      });
  };

  const onDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (blocked || e.button !== 0 || secondFingerRef.current) return;
    if (fingerRef.current && (!winCoreDirect || e.pointerType !== 'touch' || fingerRef.current.id === e.pointerId)) return;
    e.preventDefault();
    try { e.currentTarget.setPointerCapture(e.pointerId); } catch { /* 忽略 */ }
    const p = at(e);
    if (fingerRef.current) {
      const first = fingerRef.current.last;
      const distance = fingerDistance(first, p, e.currentTarget);
      secondFingerRef.current = {
        id: e.pointerId,
        last: p,
        distance: Math.max(1, distance),
        center: { x: (p.x + first.x) / 2, y: (p.y + first.y) / 2 },
      };
      window.clearTimeout(holdTimerRef.current);
      setActiveTouch(null);
      return;
    }
    fingerRef.current = { id: e.pointerId, from: p, last: p, t: performance.now(), moved: false, holdMs: 0, zoom: winCoreDirect && e.altKey };
    setActiveTouch({ from: p, current: p, held: false, moved: false });
    window.clearTimeout(holdTimerRef.current);
    holdTimerRef.current = window.setTimeout(() => {
      setActiveTouch((prev) => (prev && !prev.moved ? { ...prev, held: true } : prev));
    }, 550);
  };
  const onMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const f = fingerRef.current;
    const second = secondFingerRef.current;
    if (second && f) {
      if (e.pointerId === f.id) f.last = at(e);
      if (e.pointerId === second.id) second.last = at(e);
      return;
    }
    if (!f || f.id !== e.pointerId) return;
    const next = at(e);
    f.last = next;
    const moved = f.moved || Math.hypot(next.x - f.from.x, next.y - f.from.y) > 0.02;
    if (moved && !f.moved) {
      f.holdMs = performance.now() - f.t;
      f.moved = true;
      window.clearTimeout(holdTimerRef.current);
      holdTimerRef.current = 0;
    }
    setActiveTouch((prev) => (prev ? { ...prev, current: next, moved, held: moved ? false : prev.held } : null));
  };
  const onUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const first = fingerRef.current;
    const second = secondFingerRef.current;
    if (first && second && (first.id === e.pointerId || second.id === e.pointerId)) {
      if (first.id === e.pointerId) first.last = at(e);
      else second.last = at(e);
      const scale = fingerDistance(first.last, second.last, e.currentTarget) / second.distance;
      secondFingerRef.current = null;
      lift();
      if (e.type === 'pointerup' && scale > 0 && Math.abs(scale - 1) > 0.02) {
        void sendAction({ op: 'zoom', ...second.center, scale }).catch((err) =>
          flashNotice(err instanceof Error ? err.message : String(err)),
        );
      }
      return;
    }
    if (fingerRef.current?.id !== e.pointerId) return;
    lift(e.type === 'pointerup' ? at(e) : undefined);
  };

  const togglePin = async () => {
    const next = !pinned;
    setPinned(next);
    try {
      await deviceRpc('floatPin', { alwaysOnTop: next });
    } catch (err) {
      setPinned(!next);
      flashNotice(err instanceof Error ? err.message : String(err));
    }
  };

  const submitText = async (e: React.FormEvent) => {
    e.preventDefault();
    const value = text.trim();
    if (!value || sending || blocked) return;
    setSending(true);
    try {
      await sendAction({ op: 'input', text: value });
      setText('');
      setInputOpen(false);
    } catch (err) {
      flashNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setSending(false);
    }
  };

  const takeShot = async () => {
    const canvas = canvasRef.current;
    if (!canvas?.width) return;
    try {
      if (await deviceRpc<boolean>('saveShot', { device: deviceId, data: canvas.toDataURL('image/png') })) {
        flashNotice('截图已保存');
      }
    } catch (err) {
      flashNotice(err instanceof Error ? err.message : String(err));
    }
  };

  const answerAgent = async (approved: boolean) => {
    if (!agent?.ask || answering) return;
    setAnswering(true);
    try {
      await deviceRpc('answerAgent', { device: deviceId, id: agent.ask.id, approved, note: '' });
      setAgent((prev) => (prev ? { ...prev, ask: undefined } : prev));
    } catch (err) {
      flashNotice(err instanceof Error ? err.message : String(err));
    } finally {
      setAnswering(false);
    }
  };

  const screenW = frameSize.width > 0 ? frameSize.width : Math.round(1000 * (ctx?.aspect || 9 / 19.4));
  const screenH = frameSize.height > 0 ? frameSize.height : 1000;
  const aspect = screenW / screenH;
  const geometry = React.useMemo(
    () =>
      resolveDeviceFrame({
        platform,
        model: device?.model,
        productType: device?.productType,
        name: device?.name,
        brand: device?.brand,
        screenWidth: screenW,
        screenHeight: screenH,
        displayMetrics,
      }),
    [platform, device?.model, device?.productType, device?.name, device?.brand, screenW, screenH, displayMetrics],
  );
  const fitSize = React.useMemo(
    () => computeFitScreenSize(geometry, aspect, viewport.width, viewport.height, 2400),
    [geometry, aspect, viewport.width, viewport.height],
  );

  return (
    <div className="tp-root tp-float-root">
      {agent && (
        <div className="tp-float-banner" role="status">
          <Bot aria-hidden="true" />
          <span>{agent.ask ? agent.ask.text : `${agent.agent} 正在操作`}</span>
          {agent.ask ? (
            agent.ask.kind === 'handoff' ? (
              <button type="button" className="tp-mini" data-primary="true" disabled={answering} onClick={() => void answerAgent(true)}>
                交还 AI
              </button>
            ) : (
              <>
                <button type="button" className="tp-mini" disabled={answering} onClick={() => void answerAgent(false)}>拒绝</button>
                <button type="button" className="tp-mini" data-primary="true" disabled={answering} onClick={() => void answerAgent(true)}>允许</button>
              </>
            )
          ) : (
            <Button
              variant="danger-ghost"
              size="sm"
              type="button"
              onClick={() => void deviceRpc('stopAgent', { device: deviceId, generation: agent.generation }).catch(() => {})}
            >
              停止
            </Button>
          )}
        </div>
      )}
      <div className="tp-float-viewport" ref={viewportRef}>
        {loadError ? (
          <div className="tp-float-empty">
            <p>{loadError}</p>
            <button type="button" className="tp-primary" onClick={() => void deviceRpc('floatDock').catch(() => window.close())}>
              返回主窗口
            </button>
          </div>
        ) : (
          <DevicePhoneFrame
            geometry={geometry}
            screenWidth={fitSize.width}
            screenHeight={fitSize.height}
          >
            <div className="tp-screen" data-blocked={blocked ? 'true' : undefined}>
              <canvas
                ref={canvasRef}
                aria-label="设备画面"
                onPointerDown={onDown}
                onPointerMove={onMove}
                onPointerUp={onUp}
                onPointerCancel={onUp}
                onLostPointerCapture={onUp}
                onContextMenu={(e) => e.preventDefault()}
              />
              <div className="tp-touch-layer" aria-hidden="true">
                {activeTouch && activeTouch.moved && (
                  <svg className="tp-touch-svg" viewBox="0 0 100 100" preserveAspectRatio="none">
                    <line
                      x1={activeTouch.from.x * 100}
                      y1={activeTouch.from.y * 100}
                      x2={activeTouch.current.x * 100}
                      y2={activeTouch.current.y * 100}
                    />
                  </svg>
                )}
                {activeTouch && (
                  <span
                    className="tp-touch-ring"
                    data-state={activeTouch.held ? 'held' : 'active'}
                    style={{ left: `${activeTouch.current.x * 100}%`, top: `${activeTouch.current.y * 100}%` }}
                  />
                )}
                {touchCues.map((cue) => (
                  <React.Fragment key={cue.id}>
                    {cue.kind === 'swipe' && cue.to && (
                      <svg className="tp-touch-svg" data-status={cue.status} viewBox="0 0 100 100" preserveAspectRatio="none">
                        <line x1={cue.from.x * 100} y1={cue.from.y * 100} x2={cue.to.x * 100} y2={cue.to.y * 100} />
                      </svg>
                    )}
                    <span
                      className="tp-touch-ring"
                      data-kind={cue.kind}
                      data-status={cue.status}
                      style={{
                        left: `${(cue.to ?? cue.from).x * 100}%`,
                        top: `${(cue.to ?? cue.from).y * 100}%`,
                      }}
                    />
                  </React.Fragment>
                ))}
              </div>
              {link !== 'live' && (
                <div className="tp-screen-note" data-failed={link === 'failed' ? 'true' : undefined} data-has-frame={hasFrame ? 'true' : undefined}>
                  {link === 'failed' ? (
                    <WifiOff className="tp-screen-icon" aria-hidden="true" />
                  ) : (
                    <LoaderCircle className="tp-spin tp-screen-icon" aria-hidden="true" />
                  )}
                  <span className="tp-screen-title">
                    {link === 'failed' ? (linkNote || '画面已中断') : '正在读取画面'}
                  </span>
                  {link === 'failed' && (
                    <div className="tp-screen-actions">
                      <button type="button" className="tp-primary" onClick={reconnectStream}>
                        重新连接
                      </button>
                    </div>
                  )}
                </div>
              )}
            </div>
          </DevicePhoneFrame>
        )}
      </div>
      {notice && <div className="tp-float-notice" role="status">{notice}</div>}
      <div className="tp-float-dock" ref={dockRef}>
        <div className="tp-controls">
          <button
            type="button"
            title={pinned ? '取消置顶' : '窗口置顶'}
            aria-label={pinned ? '取消置顶' : '窗口置顶'}
            aria-pressed={pinned}
            onClick={() => void togglePin()}
          >
            {pinned ? <Pin /> : <PinOff />}
          </button>
          <button
            type="button"
            title="主屏幕"
            aria-label="主屏幕"
            disabled={blocked}
            onClick={() => void sendAction({ op: 'home' }).catch((e) => flashNotice(e instanceof Error ? e.message : String(e)))}
          >
            <House />
          </button>
          <button
            type="button"
            title="文本输入"
            aria-label="文本输入"
            aria-expanded={inputOpen}
            disabled={blocked || !!agent}
            onClick={() => setInputOpen((v) => !v)}
          >
            <Keyboard />
          </button>
          <button
            type="button"
            title="截图"
            aria-label="截图"
            disabled={link !== 'live'}
            onClick={() => void takeShot()}
          >
            <Camera />
          </button>
          <button
            type="button"
            title="收回到主窗口"
            aria-label="收回到主窗口"
            onClick={() => void deviceRpc('floatDock').catch(() => window.close())}
          >
            <Minimize2 />
          </button>
        </div>
        {inputOpen && (
          <div className="tp-pop tp-float-pop" role="dialog" aria-label="文本输入">
            <h4>文本输入</h4>
            <form onSubmit={(e) => void submitText(e)}>
              <input
                type="text"
                autoFocus
                value={text}
                placeholder="发送到当前输入框"
                aria-label="发送到手机的文本"
                onChange={(e) => setText(e.target.value)}
              />
              <button type="submit" className="tp-primary" disabled={sending || blocked || !text.trim()}>
                {sending ? '发送中' : '发送'}
              </button>
            </form>
          </div>
        )}
      </div>
    </div>
  );
}
