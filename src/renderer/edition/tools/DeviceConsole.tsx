import * as React from 'react';
import { createPortal } from 'react-dom';
import { Menu } from '@base-ui/react/menu';
import {
  Bot,
  Camera,
  Check,
  ChevronDown,
  ChevronLeft,
  Circle,
  CirclePlay,
  Ellipsis,
  FolderOpen,
  House,
  Keyboard,
  Link,
  LoaderCircle,
  Pencil,
  Plus,
  QrCode,
  RotateCw,
  Smartphone,
  Square,
  TabletSmartphone,
  Trash2,
  Unlink,
  X,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { Switch } from '@/components/ui/switch';
import { ProviderIcon, type ProviderIconKind } from '@/features/settings/ProviderIcon';
import { useBridge } from '@/bridge/store';
import { showToast } from '@/lib/toast';

/** 设备服务报告的一台手机。 */
interface Device {
  id: string;
  platform: string;
  name: string;
  model: string;
  os: string;
  connection: string;
  endpoint?: string;
  state: string;
  setup: string;
}
interface AgentTask {
  generation?: string;
  device: string;
  agent: string;
  title: string;
  state: string;
  /** AI 正在等待的审批或交还。 */
  ask?: { id: string; kind: 'approval' | 'handoff'; text: string; details?: string };
}
type RowKind = 'action' | 'system';
interface Row {
  id: number;
  time: string;
  text: string;
  failed?: boolean;
  kind?: RowKind;
}
interface Point {
  x: number;
  y: number;
}
interface TouchCue {
  id: number;
  from: Point;
  to?: Point;
  kind: 'tap' | 'hold' | 'swipe';
  status: 'pending' | 'done' | 'failed';
}
interface ActiveTouch {
  from: Point;
  current: Point;
  held: boolean;
  moved: boolean;
}
interface ActionReceipt {
  ok: boolean;
  error?: string;
  action: { from?: Point; to?: Point; durationMs?: number; screen?: { unit: string } };
}

function describeGesture(op: string, from: string, to: string, durationMs: number) {
  if (op === 'swipe') return `滑动 ${from} → ${to}（${durationMs} 毫秒）`;
  if (op === 'hold') return `长按 ${from}（${durationMs} 毫秒）`;
  return `点击 ${from}`;
}

function describeUsbAction(action: Record<string, unknown>, receipt?: ActionReceipt) {
  if (action.op === 'home') return '返回主屏幕';
  if (action.op === 'zoom') return `双指缩放 ${Number(action.scale).toFixed(2)} 倍`;
  if (action.op === 'drag') return '长按拖动';
  if (action.op === 'input') {
    const value = String(action.text);
    return action.submit ? `GM 命令 ${value.replace(/\n$/, '')}` : `输入 ${value}`;
  }
  const point = (resolved: Point | undefined, x: unknown, y: unknown) =>
    resolved ? `(${resolved.x}, ${resolved.y}) ${receipt?.action.screen?.unit || 'pt'}` : `(${Math.round(Number(x) * 100)}%, ${Math.round(Number(y) * 100)}%)`;
  return describeGesture(String(action.op), point(receipt?.action.from, action.x, action.y),
    point(receipt?.action.to, action.endX, action.endY), receipt?.action.durationMs ?? Math.round(Number(action.duration) * 1000));
}
/** 录制的一条镜像输入，`at` 为相对录制开始的毫秒数。 */
type Recorded = { at: number; msg: Record<string, unknown> };
/** 录制里的每条操作（点击、滑动、主屏幕、输入）算一步。 */
const isStep = (msg: Record<string, unknown>) => !!msg.op;
const seconds = (ms: number) => `${Math.max(1, Math.round(ms / 1000))} 秒`;
/** 一段已完成的录制。按设备保存在本机，切换设备或重启 Deck 后仍可回放。 */
type Take = { id: string; name: string; created: number; list: Recorded[] };
const takeKey = (device: string) => `xwxdeck.deviceTakes.v1:${device}`;
const takeSteps = (take: Take) => take.list.filter((r) => isStep(r.msg)).length;
const takeLength = (take: Take) => (take.list.length ? take.list[take.list.length - 1].at : 0);
function loadTakes(device: string): Take[] {
  if (!device) return [];
  try {
    const value: unknown = JSON.parse(localStorage.getItem(takeKey(device)) || '[]');
    return Array.isArray(value)
      ? value.filter((t): t is Take => !!t && typeof t.id === 'string' && Array.isArray(t.list) && t.list.every((r: Recorded) => isStep(r.msg)))
      : [];
  } catch {
    return [];
  }
}
function nextTakeName(takes: Take[]) {
  const used = new Set(takes.map((t) => t.name));
  let n = takes.length + 1;
  while (used.has(`录制 ${n}`)) n++;
  return `录制 ${n}`;
}
type View = 'choose' | 'guide' | 'live';
/** 一个可写入 MCP 的客户端及其接入状态。 */
type ClientLink = {
  id: string;
  label: string;
  icon: string;
  client: string;
  found: boolean;
  settings?: string;
  state: 'linked' | 'other' | 'none' | 'broken';
  note: string;
  hint: string;
  extension?: boolean;
};
type Platform = 'ios' | 'android';
type LinkState = 'connecting' | 'live' | 'ended' | 'failed';

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const clock = () =>
  new Date().toLocaleTimeString('zh-CN', { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' });
let rowId = 0;
let cueId = 0;
const row = (text: string, failed = false, kind: RowKind = 'action'): Row => ({ id: ++rowId, time: clock(), text, failed, kind });

/** 把设备服务的准备步骤换成中文引导。返回当前步骤序号（从 0 开始）和提示。 */
function guideOf(device: Device | undefined) {
  const setup = device?.setup || '';
  const windows = document.documentElement.dataset.platform === 'win32';
  const phoneStep = windows ? '准备开发者磁盘映像' : setup === 'update_helper' ? '更新 XwX Phone' : setup === 'start_helper' ? '启动 XwX Phone' : '安装 XwX Phone';
  const steps = ['连接设备', '信任这台电脑', '开启开发者模式', phoneStep];
  if (!device) return { steps, now: 0, hint: windows ? '请在电脑上安装「Apple 设备」，用 USB 连接并解锁 iOS 27 或更高版本的设备。' : '首次用 USB 连接并解锁设备，按提示信任这台 Mac。配对后，设备和 Mac 接入同一局域网即可拔线。', action: '' };

  if (windows && setup === 'no_disk_image') return { steps, now: 3, hint: '可以使用本机映像文件夹，或从 DeveloperDiskImage 下载并校验第三方映像。', action: 'mountDiskImage' };
  if (windows && setup === 'update') return { steps, now: 0, hint: 'Windows 免安装连接需要 iOS 27 或更高版本。', action: '' };
  if (setup === 'checking') return { steps, now: 0, hint: '正在检查设备连接。', action: '' };
  if (setup === 'usb_trust')
    return { steps, now: 1, hint: '解锁 iPhone，在手机上轻点「信任」，然后输入锁屏密码。确认后会自动继续。', action: 'requestUsbTrust' };
  if (device.state === 'unauthorized' || ['trust', 'trust_record', 'passcode'].includes(setup)) {
    const hint =
      setup === 'passcode'
        ? '在手机上输入锁屏密码。'
        : setup === 'trust_record'
          ? '手机已信任电脑，系统配对记录需要更新。重新插拔数据线后再试。'
          : '解锁手机，轻点「信任」并输入锁屏密码。';
    return { steps, now: 1, hint, action: setup !== 'passcode' ? 'pairDevice' : '' };
  }
  if (setup === 'developer_mode')
    return { steps, now: 2, hint: '在手机上打开「设置 → 隐私与安全性 → 开发者模式」。按提示重启，再解锁并确认开启。', action: '' };
  const hints: Record<string, string> = {
    unlock: '解锁手机，电脑会继续准备。',
    preparing: '电脑正在准备测试组件，请稍候。',
    no_disk_image: '正在准备开发者磁盘映像。',
    disk_image: '开发者磁盘映像没有装载成功，正在重试。',
    disk_image_refused: '开发者磁盘映像版本过旧，需要更新的 Xcode。',
    install_helper: '请选择已为此设备签名的手机助手 IPA。安装后即可在电脑上操作手机。',
    update_helper: '更新完成后会自动进入工作台。',
    start_helper: '启动后会自动进入工作台。',
    unknown: '读取设备状态失败。',
    update: '手机系统版本过低。',
    media_in_use: '手机正在使用相机或麦克风，结束后继续。',
    connection: '当前连接方式不可用，请改用数据线连接。',
  };
  return {
    steps,
    now: 3,
    hint: hints[setup] || (device.state === 'online' ? '正在连接画面。' : '电脑正在准备设备，请稍候。'),
    action: ({ install_helper: 'installHelper', update_helper: 'installHelper', start_helper: 'startHelper', unknown: 'retryCheck' } as Record<string, string>)[setup] || '',
  };
}

/** 设备列表里的一句状态。 */
function deviceStatus(d: Device) {
  if (d.state === 'online') return d.connection === 'wifi' ? '无线已连接' : 'USB 已连接';
  const labels: Record<string, string> = {
    trust: '等待信任',
    usb_trust: '等待信任',
    passcode: '需要输入锁屏密码',
    developer_mode: '需开启开发者模式',
    install_helper: '需安装 XwX Phone',
    update_helper: '需更新 XwX Phone',
  };
  if (labels[d.setup]) return labels[d.setup];
  if (d.state === 'unauthorized') return '等待授权';
  return d.state === 'offline' || d.state === 'disconnected' ? '未连接' : '准备中';
}

function AppleGlyph() {
  return (
    <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M16.365 1.43c0 1.14-.493 2.27-1.177 3.08-.744.9-1.99 1.57-2.987 1.57-.12 0-.23-.02-.3-.03-.01-.06-.04-.22-.04-.39 0-1.15.572-2.27 1.206-2.98.804-.94 2.142-1.64 3.248-1.68.03.13.05.28.05.43zm4.565 15.71c-.03.07-.463 1.58-1.518 3.12-.945 1.34-1.94 2.71-3.43 2.71-1.517 0-1.9-.88-3.63-.88-1.698 0-2.302.91-3.67.91-1.377 0-2.332-1.26-3.428-2.8-1.287-1.82-2.323-4.63-2.323-7.28 0-4.28 2.797-6.55 5.552-6.55 1.448 0 2.675.95 3.6.95.865 0 2.222-1.01 3.902-1.01.613 0 2.886.06 4.374 2.19-.13.09-2.383 1.37-2.383 4.19 0 3.26 2.854 4.42 2.955 4.45z" />
    </svg>
  );
}

function AndroidGlyph() {
  return (
    <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <path d="M17.523 15.341a.999.999 0 1 1 0-1.998.999.999 0 0 1 0 1.998zm-11.046 0a.999.999 0 1 1 0-1.998.999.999 0 0 1 0 1.998zm11.405-6.02 1.997-3.46a.416.416 0 0 0-.152-.567.416.416 0 0 0-.568.152l-2.022 3.503C15.63 8.262 13.863 7.88 12 7.88s-3.63.382-5.137 1.069L4.841 5.446a.416.416 0 0 0-.568-.152.416.416 0 0 0-.152.567l1.997 3.46C2.688 11.186.343 14.658 0 18.761h24c-.344-4.103-2.688-7.575-6.118-9.44z" />
    </svg>
  );
}

function SignalGlyph({ connection }: { connection: string }) {
  if (connection === 'wifi') {
    return (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden="true">
        <path d="M5 12.55a11 11 0 0 1 14.08 0" />
        <path d="M1.42 9a16 16 0 0 1 21.16 0" />
        <path d="M8.53 16.11a6 6 0 0 1 6.95 0" />
        <circle cx="12" cy="20" r=".95" fill="currentColor" stroke="none" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M12 22v-5" />
      <path d="M9 8V2h6v6" />
      <path d="M7 8h10v4a5 5 0 0 1-10 0V8Z" />
    </svg>
  );
}

function deviceSubtitle(d: Device): { os?: string; detail?: string; mono?: boolean } {
  const os = d.os ? `${d.platform === 'ios' ? 'iOS' : 'Android'} ${d.os}` : undefined;
  if (d.platform === 'android' && d.endpoint) {
    return { os, detail: d.state === 'offline' ? `上次无线 ${d.endpoint}` : d.endpoint, mono: true };
  }
  if (d.model && d.name && d.model !== d.name) return { os, detail: d.model };
  return { os };
}

export function DeviceConsole({
  active,
  expanded,
  setExpanded,
}: {
  active: boolean;
  expanded: boolean;
  setExpanded: (v: boolean) => void;
}) {
  const { api } = useBridge();
  const [view, setView] = React.useState<View>('choose');
  const [platform, setPlatform] = React.useState<Platform>(() => document.documentElement.dataset.platform === 'win32' ? 'android' : 'ios');
  const [androidMode, setAndroidMode] = React.useState<'usb' | 'wifi'>('usb');
  const [wifiStep, setWifiStep] = React.useState<'pair' | 'connect'>('pair');
  const [pairAddr, setPairAddr] = React.useState('');
  const [pairCode, setPairCode] = React.useState('');
  const [connectAddr, setConnectAddr] = React.useState('');
  // 扫码分两步：先拿二维码，再等手机确认。编号用于丢弃过期的等待结果。
  const [qr, setQr] = React.useState<{ pairing: string; image: string } | null>(null);
  const qrPairing = React.useRef('');
  const [activeRelay, setActiveRelay] = React.useState<{ platform: Platform; url: string }>();
  const relay = activeRelay?.platform === platform ? activeRelay.url : '';
  const serviceRequest = React.useRef(0);
  const [mcp, setMcp] = React.useState<{ command: string } | null>(null);
  const [devices, setDevices] = React.useState<Device[]>([]);
  const [pick, setPick] = React.useState('');
  const [skippedHelperId, setSkippedHelperId] = React.useState('');
  const [starting, setStarting] = React.useState(false);
  const [serviceError, setServiceError] = React.useState('');
  const [setupLine, setSetupLine] = React.useState('');
  const [installing, setInstalling] = React.useState('');
  const [rows, setRows] = React.useState<Row[]>([]);
  const [link, setLink] = React.useState<LinkState>('connecting');
  const [linkNote, setLinkNote] = React.useState('');
  const [control, setControl] = React.useState(false);
  const [aspect, setAspect] = React.useState(0);
  const [panel, setPanel] = React.useState<'' | 'input' | 'more'>('');
  const [text, setText] = React.useState('');
  const [gm, setGm] = React.useState(false);
  const [sending, setSending] = React.useState(false);
  const [recording, setRecording] = React.useState(false);
  // 录制列表与所属设备放在同一个状态里，切换设备时不会把上一台的录制写给下一台。
  const [takeStore, setTakeStore] = React.useState<{ device: string; list: Take[] }>({ device: '', list: [] });
  const [takeId, setTakeId] = React.useState('');
  const [renaming, setRenaming] = React.useState('');
  const [replaying, setReplaying] = React.useState(false);
  // 录制条直接显示在控制栏下方：录制中显示步数和时长，停止后保留回放入口。
  const [recordSteps, setRecordSteps] = React.useState(0);
  const [recordElapsed, setRecordElapsed] = React.useState(0);
  const [replayStep, setReplayStep] = React.useState(0);
  const [sheet, setSheet] = React.useState(false);
  const [activeTouch, setActiveTouch] = React.useState<ActiveTouch | null>(null);
  const [touchCues, setTouchCues] = React.useState<TouchCue[]>([]);
  const canvasRef = React.useRef<HTMLCanvasElement>(null);
  const recordRef = React.useRef<{ start: number; list: Recorded[] } | null>(null);
  const replayRef = React.useRef<number[]>([]);
  const deviceRef = React.useRef('');
  const stageRowRef = React.useRef<HTMLDivElement>(null);
  const inputTriggerRef = React.useRef<HTMLButtonElement>(null);
  const moreTriggerRef = React.useRef<HTMLButtonElement>(null);
  const clientTriggerRef = React.useRef<HTMLButtonElement>(null);
  const holdTimerRef = React.useRef(0);
  const cueTimersRef = React.useRef<Set<number>>(new Set());
  const inputHistoryRef = React.useRef<string[]>([]);
  const historyIndexRef = React.useRef(-1);
  const historyDraftRef = React.useRef('');

  const candidates = devices.filter((d) => (platform === 'ios' ? d.platform === 'ios' : d.platform === 'android'));
  // 「配对新设备」时忽略已有设备，等待新接入的那一台。
  const [exclude, setExclude] = React.useState<string[] | null>(null);
  const fresh = exclude ? candidates.filter((d) => !exclude.includes(d.id)) : candidates;
  const [rebooting, setRebooting] = React.useState('');
  // 重启中的手机会暂时从 USB 列表消失。期间不要自动换成另一台设备。
  const device = rebooting && !candidates.some((d) => d.id === rebooting)
    ? undefined
    : pick ? candidates.find((d) => d.id === pick) : fresh.find((d) => d.state === 'online') || fresh[0];
  const [notice, setNotice] = React.useState('');
  const deviceId = device?.id || '';
  const [probe, setProbe] = React.useState<{ id: string; step: string; error?: string } | null>(null);
  const [probeVersion, refreshProbe] = React.useReducer((version: number) => version + 1, 0);
  const [setupError, setSetupError] = React.useState('');
  const [removing, setRemoving] = React.useState('');
  const canRemove = (d?: Device) =>
    !!d && (d.platform === 'android' ? d.connection === 'wifi' || d.state === 'offline' : d.setup !== 'trust');
  const removeDevice = async (target: Device) => {
    if (removing || installing) return;
    setRemoving(target.id);
    try {
      const res = (await api.deviceConsole('removeDevice', { device: target.id, platform: target.platform })) as {
        devices?: Device[];
      };
      if (Array.isArray(res?.devices)) setDevices(res.devices);
      else await refreshDevices();
      if (target.id === deviceId || target.id === pick) {
        setPick('');
        setExclude(null);
        setSetupError('');
        setView('choose');
      }
    } catch (e) {
      showToast(message(e), 'error');
      log(message(e), true, 'system');
    } finally {
      setRemoving('');
    }
  };
  const shouldProbe = active && expanded && view !== 'choose' && platform === 'ios' && !!deviceId;
  React.useEffect(() => {
    if (!shouldProbe || installing) return;
    let disposed = false;
    let timer = 0;
    async function check() {
      try {
        const step = await api.deviceConsole('iosSetup', { device: deviceId });
        if (!disposed) setProbe({ id: deviceId, step: typeof step === 'string' ? step : '' });
      } catch (error) {
        if (!disposed) setProbe({ id: deviceId, step: 'unknown', error: message(error) });
      } finally {
        if (!disposed) timer = window.setTimeout(() => void check(), 6000);
      }
    }
    void check();
    return () => { disposed = true; window.clearTimeout(timer); };
  }, [api, deviceId, shouldProbe, installing, probeVersion]);
  const nativeStep = probe?.id === deviceId && shouldProbe ? probe?.step : '';
  const needsSetup = !!nativeStep && nativeStep !== 'ready';
  const checking = shouldProbe && probe?.id !== deviceId;
  const ready = (platform === 'ios' || !!relay) && !checking && !needsSetup && !installing && rebooting !== deviceId && (device?.state === 'online' || nativeStep === 'ready');
  const baseGuide = platform === 'android' ? (
    androidMode === 'wifi'
      ? {
          steps: ['配对无线调试', '连接无线设备'],
          now: wifiStep === 'pair' ? 0 : 1,
          hint: wifiStep === 'pair'
            ? '在手机的「无线调试」页选择「使用配对码配对设备」，填入地址和六位码。'
            : pick && device?.state === 'offline'
              ? '核对手机「无线调试」页显示的 IP 地址和端口后重试。'
              : '填写手机「无线调试」页显示的 IP 地址和端口。',
          action: '',
        }
      : {
          steps: ['连接设备', '允许 USB 调试'],
          now: device?.state === 'unauthorized' ? 1 : 0,
          hint: device?.state === 'unauthorized'
            ? '解锁手机，在手机上允许 USB 调试。授权后会自动继续。'
            : pick && device?.state === 'offline'
              ? '这台设备当前未连接。请插上 USB 数据线，或切换无线调试重新连接。'
              : '在手机的开发者选项中打开「USB 调试」，再用数据线连接电脑。',
          action: '',
        }
  ) : guideOf(device && (checking || needsSetup) ? { ...device, state: 'needs_setup', setup: checking ? 'checking' : nativeStep } : device);
  const guide = pick && !device && !rebooting
    ? { ...baseGuide, now: 0, hint: '等待所选设备重新连接。请检查数据线或局域网，也可从左上角切换设备。', action: '' }
    : rebooting
    ? { ...baseGuide, now: 0, hint: '手机正在重启。开机后解锁手机，Deck 会自动继续。', action: '' }
    : exclude && !device && (platform !== 'android' || androidMode === 'usb')
      ? { ...baseGuide, hint: platform === 'android' ? '在手机的开发者选项中打开「USB 调试」，用数据线连接电脑，或改用无线调试。' : baseGuide.hint }
      : baseGuide;
  const guideActions: Record<string, [string, string]> = {
    mountDiskImage: ['下载并挂载', '正在准备'],
    pairDevice: ['连接设备', '正在连接'],
    startHelper: ['重试启动', '正在启动'],
    retryCheck: ['重新检测', '正在检测'],
    installHelper: nativeStep === 'update_helper' ? ['更新', '正在更新'] : ['安装', '正在安装'],
  };
  const canSkipHelper = platform === 'ios' && !ready && guide.action === 'installHelper';
  const helperSkipped = view === 'live' && canSkipHelper && skippedHelperId === deviceId;
  const [trustAttempt, retryTrust] = React.useReducer((value: number) => value + 1, 0);
  const [trustError, setTrustError] = React.useState('');
  const requestingTrust = shouldProbe && view === 'guide' && device?.connection === 'usb' && nativeStep === 'usb_trust';
  React.useEffect(() => {
    setTrustError('');
    if (!requestingTrust) return;
    let left = false;
    let timer: ReturnType<typeof setTimeout>;
    const deadline = Date.now() + 90000;
    async function request() {
      try {
        const step = await api.deviceConsole('requestUsbTrust', { device: deviceId });
        if (left) return;
        if (step === 'pending' || step === 'locked') {
          if (Date.now() >= deadline) throw Error('仍在等待手机确认。解锁后可点「重试连接」继续。');
          timer = setTimeout(() => void request(), 4000);
        } else if (['developer_mode', 'install_helper', 'update_helper', 'start_helper', 'ready'].includes(String(step))) {
          if (step !== 'ready') setProbe({ id: deviceId, step: String(step) });
          refreshProbe();
        } else {
          throw Error('设备没有返回配对结果，请重试。');
        }
      } catch (error) {
        if (!left) setTrustError(message(error));
      }
    }
    // Leave a cancelled navigation or a StrictMode preflight without a native request.
    timer = setTimeout(() => void request(), 0);
    return () => { left = true; clearTimeout(timer); };
  }, [api, deviceId, requestingTrust, trustAttempt]);
  const [clientTask, setClientTask] = React.useState<AgentTask | null>(null);
  const agent = clientTask?.device === deviceId && clientTask.agent !== 'XwX Deck' ? clientTask : undefined;
  React.useEffect(() => {
    if (view !== 'live' || !active || !expanded || !deviceId) return;
    let closed = false;
    let timer = 0;
    const refresh = async () => {
      try {
        const task = await api.deviceConsole('clientTask', { device: deviceId }) as AgentTask | null;
        if (!closed) setClientTask(task);
      } finally {
        if (!closed) timer = window.setTimeout(() => void refresh().catch(() => {}), 1000);
      }
    };
    void refresh().catch(() => {});
    return () => { closed = true; window.clearTimeout(timer); setClientTask(null); };
  }, [active, api, deviceId, expanded, platform, view]);
  deviceRef.current = deviceId;
  const devicesRef = React.useRef(devices);
  devicesRef.current = devices;

  const log = React.useCallback((text: string, failed = false, kind: RowKind = 'action') => {
    setRows((prev) => [row(text, failed, kind), ...prev].slice(0, 200));
  }, []);

  React.useEffect(() => () => {
    window.clearTimeout(holdTimerRef.current);
    cueTimersRef.current.forEach((timer) => window.clearTimeout(timer));
    cueTimersRef.current.clear();
  }, []);

  // 底部浮层支持点击外部与 Esc 键关闭，关闭后归还焦点。
  React.useEffect(() => {
    if (!panel) return;
    const onPointerDown = (event: Event) => {
      const target = event.target as Node | null;
      if (target && stageRowRef.current?.contains(target)) return;
      setPanel('');
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      const target = panel === 'input' ? inputTriggerRef.current : moreTriggerRef.current;
      setPanel('');
      requestAnimationFrame(() => target?.focus());
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    document.addEventListener('keydown', onKeyDown, true);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true);
      document.removeEventListener('keydown', onKeyDown, true);
    };
  }, [panel]);

  const scheduleCueRemoval = React.useCallback((id: number, ms: number) => {
    const timer = window.setTimeout(() => {
      cueTimersRef.current.delete(timer);
      setTouchCues((prev) => prev.filter((item) => item.id !== id));
    }, ms);
    cueTimersRef.current.add(timer);
  }, []);

  const pushCue = React.useCallback((cue: Omit<TouchCue, 'id'>) => {
    const id = ++cueId;
    setTouchCues((prev) => [...prev.slice(-7), { ...cue, id }]);
    if (cue.status !== 'pending') scheduleCueRemoval(id, cue.status === 'failed' ? 680 : 380);
    return id;
  }, [scheduleCueRemoval]);

  const settleCue = React.useCallback((id: number, status: 'done' | 'failed') => {
    setTouchCues((prev) => prev.map((item) => (item.id === id ? { ...item, status } : item)));
    scheduleCueRemoval(id, status === 'failed' ? 680 : 320);
  }, [scheduleCueRemoval]);

  // 设备工具推送准备进度。
  React.useEffect(
    () =>
      api.onDeviceConsole?.((event) => {
        if (event.kind === 'setup') setSetupLine(String(event.line || ''));
      }),
    [api],
  );

  const start = React.useCallback(
    async (op: 'start' | 'restart' = 'start', target: Platform = 'ios') => {
      const request = ++serviceRequest.current;
      setStarting(true);
      setServiceError('');
      try {
        const result = (await api.deviceConsole(op,{ platform:target })) as {
          relay: string;
          devices: Device[];
          mcp?: { command: string };
        };
        if (request !== serviceRequest.current) return;
        setActiveRelay({ platform: target, url: result.relay });
        setDevices(result.devices || []);
        setMcp(result.mcp || null);
      } catch (e) {
        if (request === serviceRequest.current) setServiceError(message(e));
      } finally {
        if (request === serviceRequest.current) {
          setStarting(false);
          setSetupLine('');
        }
      }
    },
    [api],
  );

  // USB 设备列表定时刷新；打开设备菜单时立即刷新一次。
  const refreshDevices = React.useCallback(async () => {
    const request = serviceRequest.current;
    const list = (await api.deviceConsole('devices', { platform })) as Device[];
    if (request === serviceRequest.current && Array.isArray(list)) setDevices(list);
  }, [api, platform]);
  React.useEffect(() => {
    if (!expanded || !active || starting) return;
    let closed = false;
    let timer = 0;
    async function refresh() {
      try {
        if (!closed) await refreshDevices();
      } finally {
        if (!closed) timer = window.setTimeout(() => void refresh().catch(() => {}), 4000);
      }
    }
    void refresh().catch(() => {});
    return () => { closed = true; window.clearTimeout(timer); };
  }, [refreshDevices, expanded, active, starting]);

  // 准备完成的设备直接进入画面；画面中设备掉线时回到引导。
  React.useEffect(() => {
    if (!helperSkipped && skippedHelperId) setSkippedHelperId('');
    if (view === 'guide' && ready) setView('live');
    if (view === 'live' && !ready && !helperSkipped && !starting) setView('guide');
  }, [view, ready, starting, helperSkipped, skippedHelperId]);

  // 进入画面时打开操作日志，离开时关闭。
  React.useEffect(() => {
    if (view !== 'live' || !deviceId || !expanded) return;
    const d = devicesRef.current.find((x) => x.id === deviceId);
    setRows([row('设备已连接', false, 'system')]);
    let session: string | undefined;
    const connectRun = actionQueue.current.then(async () => {
      const result = await api.deviceConsole('connect', { device: deviceId, name: d?.name, model: d?.model, os: d?.os, platform: d?.platform }) as { session?: string } | null;
      session = result?.session;
    });
    actionQueue.current = connectRun.catch(() => {});
    void connectRun.catch((e) => log(message(e), true, 'system'));
    return () => {
      recordRef.current = null;
      setRecording(false);
      setActiveTouch(null);
      setTouchCues([]);
      actionQueue.current = actionQueue.current.then(async () => {
        if (session) await api.deviceConsole('disconnect', { session });
      }).catch((e) => log(message(e), true, 'system'));
    };
  }, [api, view, deviceId, expanded, log]);

  // 画面：经 Deck 本机中转连接设备服务的网页镜像，使用 WebCodecs 解码。
  // 与进入画面使用同一个就绪条件。设备列表和原生检测不一致时，画面不能停在读取中。
  const streaming = active && expanded && view === 'live' && ready && !!relay && !!deviceId;
  const [streamEpoch, reconnectStream] = React.useReducer((value: number) => value + 1, 0);
  const [stalled, setStalled] = React.useState(false);
  React.useEffect(() => {
    setStalled(false);
    if (!active || !expanded || view !== 'live' || helperSkipped || link === 'live') return;
    const timer = window.setTimeout(() => setStalled(true), 12000);
    return () => window.clearTimeout(timer);
  }, [active, expanded, view, helperSkipped, link, deviceId, streamEpoch]);
  // ---------- 手动输入 ----------
  React.useEffect(() => {
    if (!streaming) return;
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext('2d');
    if (!canvas || !ctx) return;
    let closed = false;
    let socket: WebSocket;
    let timer = 0;
    let useVideo = platform === 'ios' && document.documentElement.dataset.platform === 'win32' && typeof VideoDecoder !== 'undefined';
    let decoder: VideoDecoder | undefined;
    function paint(image: CanvasImageSource, width: number, height: number) {
      if (closed) return;
      if (canvas!.width !== width || canvas!.height !== height) {
        canvas!.width = width; canvas!.height = height;
        setAspect(width / height);
      }
      ctx!.drawImage(image, 0, 0);
      setControl(true); setLink('live'); setLinkNote('');
    }
    let latest: Blob | null = null;
    let drawing = false;
    async function draw() {
      if (drawing) return;
      drawing = true;
      try {
        while (latest && !closed) {
          const frame = latest; latest = null;
          const image = await createImageBitmap(frame);
          paint(image, image.width, image.height);
          image.close();
        }
      } catch (error) {
        if (!closed) {setLink('failed'); setControl(false); setLinkNote(message(error));}
      } finally { drawing = false; }
    }
    function connect() {
      let reported = false;
      setControl(false); setLink('connecting'); setLinkNote('');
      socket = new WebSocket(relay + '&device=' + encodeURIComponent(deviceId) + (useVideo ? '&codec=h264' : ''));
      if (useVideo) {
        socket.binaryType = 'arraybuffer';
        decoder = new VideoDecoder({
          output(frame) {
            try { paint(frame, frame.displayWidth, frame.displayHeight); } finally { frame.close(); }
          },
          error() { useVideo = false; socket.close(); },
        });
      }
      socket.onmessage = event => {
        if (typeof event.data === 'string') {
          // 设备工具已说明画面中断的原因。等待用户选择恢复方式，不再反复重启手机上的服务。
          reported = true;
          setLinkNote(event.data); setLink('failed');
          log(`画面中断：${event.data}`, true);
          return;
        }
        if (event.data instanceof ArrayBuffer && decoder) {
          const data = new Uint8Array(event.data);
          const key = data.length > 7 && (data[4] & 31) === 7;
          try {
            if (key) {
              const profile = Array.from(data.subarray(5, 8), n => n.toString(16).padStart(2, '0')).join('');
              decoder.configure({ codec: 'avc1.' + profile, optimizeForLatency: true });
            }
            if (decoder.state === 'configured') decoder.decode(new EncodedVideoChunk({
              type: key ? 'key' : 'delta', timestamp: Math.round(performance.now() * 1000), data,
            }));
          } catch { useVideo = false; socket.close(); }
          return;
        }
        latest = event.data as Blob; void draw();
      };
      socket.onclose = () => {
        if (decoder && decoder.state !== 'closed') decoder.close();
        decoder = undefined;
        if (closed) return;
        setControl(false); setLink('failed');
        if (!reported) timer = window.setTimeout(connect, 1800);
      };
    }
    connect();
    return () => {closed = true; latest=null; clearTimeout(timer); socket.close(); setControl(false);};
  }, [streaming, relay, deviceId, device?.connection, streamEpoch, log, platform]);

  const actionQueue = React.useRef(Promise.resolve());
  const usbAction = (action: Record<string, unknown>, step?: number, total = 0) => {
    const source = step === undefined ? 'manual' : 'replay';
    const prefix = step === undefined ? '' : `回放 ${step}/${total} `;
    const target = deviceId;
    const rec = source === 'manual' ? recordRef.current : null;
    const at = rec ? performance.now() - rec.start : 0;
    const run = actionQueue.current.then(async () => {
      if (target !== deviceRef.current) throw Error('已切换设备');
      let receipt: ActionReceipt;
      try {
        receipt = await api.deviceConsole(platform === 'android' ? 'androidAction' : 'iosAction', { ...action, source, step, totalSteps: step ? total : undefined, device: target }) as ActionReceipt;
      } catch (error) {
        throw Error(`${prefix}${describeUsbAction(action)}失败：${message(error)}`);
      }
      const label = prefix + describeUsbAction(action, receipt);
      if (!receipt.ok) throw Error(`${label}失败：${receipt.error}`);
      if (target === deviceRef.current) log(label);
      if (rec && rec === recordRef.current) { rec.list.push({ at, msg: action }); setRecordSteps(n => n + 1); }
    });
    actionQueue.current = run.catch(() => {});
    return run;
  };
  // 交还期间由用户操作手机，画面保持可控。
  const blocked = !control || (!!agent && agent.ask?.kind !== 'handoff') || replaying || helperSkipped;
  React.useEffect(() => {
    if ((blocked || !!agent) && panel === 'input') setPanel('');
  }, [blocked, agent, panel]);
  const coreGestures = platform === 'ios' && document.documentElement.dataset.platform === 'win32';
  const finger = React.useRef<{ id: number; from: Point; last: Point; t: number; moved: boolean; holdMs: number; zoom: boolean } | null>(null);
  const secondFinger = React.useRef<{ id: number; last: Point; distance: number; center: Point } | null>(null);
  React.useEffect(() => {
    finger.current = null;
    secondFinger.current = null;
    window.clearTimeout(holdTimerRef.current);
    setActiveTouch(null);
  }, [deviceId, blocked, view]);
  const at = (e: React.PointerEvent<HTMLCanvasElement>): Point => {
    const r = e.currentTarget.getBoundingClientRect();
    return {
      x: Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)),
      y: Math.min(1, Math.max(0, (e.clientY - r.top) / r.height)),
    };
  };
  const fail = (e: unknown) => { log(message(e), true); showToast(message(e), 'error'); };
  const fingerDistance = (a: Point, b: Point, canvas: HTMLCanvasElement) => {
    const bounds = canvas.getBoundingClientRect();
    return Math.hypot((a.x - b.x) * bounds.width, (a.y - b.y) * bounds.height);
  };
  const lift = (p?: Point) => {
    const f = finger.current;
    finger.current = null;
    window.clearTimeout(holdTimerRef.current);
    holdTimerRef.current = 0;
    setActiveTouch(null);
    if (!f || !p) return;
    const duration = (performance.now() - f.t) / 1000;
    const swipe = Math.hypot(p.x - f.from.x, p.y - f.from.y) > 0.02;
    if (f.zoom) {
      if (swipe) void usbAction({ op: 'zoom', ...f.from, scale: 2 ** ((f.from.y - p.y) * 3) }).catch(fail);
      return;
    }
    const kind = swipe ? 'swipe' : duration > 0.55 ? 'hold' : 'tap';
    const drag = coreGestures && swipe && f.holdMs >= 550;
    const id = pushCue({ from: f.from, to: swipe ? p : undefined, kind, status: 'pending' });
    void usbAction({ op: drag ? 'drag' : kind, ...f.from, endX: p.x, endY: p.y, duration: drag ? Math.max(0.05, duration - f.holdMs / 1000) : duration, ...(drag ? { holdMs: f.holdMs } : {}) })
      .then(() => settleCue(id, 'done'))
      .catch((e) => {
        settleCue(id, 'failed');
        fail(e);
      });
  };
  const onDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (blocked || e.button !== 0 || secondFinger.current) return;
    if (finger.current && (!coreGestures || e.pointerType !== 'touch' || finger.current.id === e.pointerId)) return;
    e.preventDefault();
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      /* 指针已释放 */
    }
    const p = at(e);
    if (finger.current) {
      const first = finger.current.last;
      const distance = fingerDistance(first, p, e.currentTarget);
      secondFinger.current = { id: e.pointerId, last: p, distance: Math.max(1, distance), center: { x: (p.x + first.x) / 2, y: (p.y + first.y) / 2 } };
      window.clearTimeout(holdTimerRef.current);
      setActiveTouch(null);
      return;
    }
    finger.current = { id: e.pointerId, from: p, last: p, t: performance.now(), moved: false, holdMs: 0, zoom: coreGestures && e.altKey };
    setActiveTouch({ from: p, current: p, held: false, moved: false });
    window.clearTimeout(holdTimerRef.current);
    holdTimerRef.current = window.setTimeout(() => {
      setActiveTouch((prev) => (prev && !prev.moved ? { ...prev, held: true } : prev));
    }, 550);
  };
  const onMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const f = finger.current;
    const second = secondFinger.current;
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
    const first = finger.current, second = secondFinger.current;
    if (first && second && (first.id === e.pointerId || second.id === e.pointerId)) {
      if (first.id === e.pointerId) first.last = at(e); else second.last = at(e);
      const scale = fingerDistance(first.last, second.last, e.currentTarget) / second.distance;
      secondFinger.current = null;
      lift();
      if (e.type === 'pointerup' && scale > 0 && Math.abs(scale - 1) > 0.02) void usbAction({ op: 'zoom', ...second.center, scale }).catch(fail);
      return;
    }
    if (finger.current?.id !== e.pointerId) return;
    lift(e.type === 'pointerup' ? at(e) : undefined);
  };

  const home = () => {
    if (!blocked) void usbAction({ op: 'home' }).catch(fail);
  };

  const submitText = async (e: React.FormEvent) => {
    e.preventDefault();
    const value = text.trim();
    if (!value || sending || blocked) return;
    setSending(true);
    try {
      await usbAction({ op: 'input', text: gm ? value + '\n' : value, submit: gm });
      inputHistoryRef.current = [value, ...inputHistoryRef.current.filter((item) => item !== value)].slice(0, 30);
      historyIndexRef.current = -1;
      historyDraftRef.current = '';
      setText('');
    } catch (err) {
      log(message(err), true);
    } finally {
      setSending(false);
    }
  };

  const onTextKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
    const history = inputHistoryRef.current;
    if (!history.length) return;
    e.preventDefault();
    if (e.key === 'ArrowUp') {
      if (historyIndexRef.current === -1) historyDraftRef.current = text;
      const next = Math.min(history.length - 1, historyIndexRef.current + 1);
      historyIndexRef.current = next;
      setText(history[next]);
    } else if (historyIndexRef.current >= 0) {
      const next = historyIndexRef.current - 1;
      historyIndexRef.current = next;
      setText(next === -1 ? historyDraftRef.current : history[next]);
    }
  };

  const toggleRecording = async () => {
    const next = !recording;
    if (next) {
      const session = { start: performance.now(), list: [] as Recorded[] };
      recordRef.current = session;
      setRecordSteps(0);
      setRecordElapsed(0);
      setRecording(true);
      log('开始录制');
      const startRun = actionQueue.current.then(async () => {
        await api.deviceConsole('recording', { start: true });
      });
      actionQueue.current = startRun.catch(() => {});
      try {
        await startRun;
      } catch (e) {
        if (recordRef.current === session) {
          recordRef.current = null;
          setRecording(false);
        }
        log(message(e), true);
      }
      return;
    }
    await actionQueue.current;
    const list = recordRef.current?.list || [];
    recordRef.current = null;
    setRecording(false);
    try {
      await api.deviceConsole('recording', { start: false });
    } catch (e) {
      log(message(e), true);
      return;
    }
    const count = list.filter(r => isStep(r.msg)).length;
    if (count) {
      // 每次录制追加为新的一段，不覆盖之前的录制。
      const take: Take = { id: `t${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`, name: nextTakeName(takes), created: Date.now(), list };
      setTakes((prev) => [take, ...prev]);
      setTakeId(take.id);
      log(`录制完成，已保存为「${take.name}」，共 ${count} 步`);
    } else {
      log('未录到操作，没有保存这次录制');
    }
  };
  React.useEffect(() => {
    if (!recording) return;
    const timer = window.setInterval(() => {
      const rec = recordRef.current;
      if (rec) setRecordElapsed(performance.now() - rec.start);
    }, 500);
    return () => window.clearInterval(timer);
  }, [recording]);
  React.useEffect(() => {recordRef.current=null;setRecording(false);}, [deviceId,view]);
  // 录制按设备保存。先读出当前设备的列表，之后每次变化写回。
  const takes = takeStore.device === deviceId ? takeStore.list : [];
  const setTakes = (update: (list: Take[]) => Take[]) =>
    setTakeStore((store) => (store.device === deviceId ? { device: deviceId, list: update(store.list) } : store));
  React.useEffect(() => {
    const list = loadTakes(deviceId);
    setTakeStore({ device: deviceId, list });
    setTakeId(list[0]?.id || '');
    setRenaming('');
  }, [deviceId]);
  React.useEffect(() => {
    const { device, list } = takeStore;
    if (!device) return;
    try {
      if (list.length) localStorage.setItem(takeKey(device), JSON.stringify(list));
      else localStorage.removeItem(takeKey(device));
    } catch (e) {
      log(`录制保存失败：${message(e)}`, true);
    }
  }, [takeStore, log]);
  const current = takes.find((t) => t.id === takeId) || takes[0];
  const [playing, setPlaying] = React.useState<Take | null>(null);
  const steps = playing ? takeSteps(playing) : 0;
  const removeTake = (take: Take) => {
    setTakes((prev) => prev.filter((t) => t.id !== take.id));
    if (take.id === takeId) setTakeId('');
    log(`已删除「${take.name}」`);
  };
  const renameTake = (take: Take, name: string) => {
    const next = name.trim();
    setRenaming('');
    if (!next || next === take.name) return;
    setTakes((prev) => prev.map((t) => (t.id === take.id ? { ...t, name: next } : t)));
  };
  const replayGeneration = React.useRef(0);
  const stopReplay = React.useCallback(() => {
    replayGeneration.current++;
    replayRef.current.forEach((t) => clearTimeout(t));
    replayRef.current = [];
    setReplaying(false);
  }, []);
  React.useEffect(() => stopReplay, [stopReplay, deviceId, view]);
  const replay = (take: Take | undefined) => {
    if (!take?.list.length || blocked) return;
    const recorded = take.list;
    const steps = takeSteps(take);
    setPanel('');
    setTakeId(take.id);
    setPlaying(take);
    setReplaying(true);
    setReplayStep(0);
    log(`回放「${take.name}」，共 ${steps} 步`);
    void api.deviceConsole('log', { event: 'replayStarted', details: { steps, take: take.name } }).catch(() => undefined);
    const generation = ++replayGeneration.current;
    const started = performance.now();
    void (async () => {
      try {
        for (const [index, step] of recorded.entries()) {
          const delay = step.at - (performance.now() - started);
          if (delay > 0) await new Promise((resolve) => setTimeout(resolve, delay));
          if (generation !== replayGeneration.current) return;
          setReplayStep(index + 1);
          await usbAction(step.msg, index + 1, recorded.length);
        }
        if (generation === replayGeneration.current) log('回放完成');
      } catch (e) {
        log(message(e), true);
      } finally {
        if (generation === replayGeneration.current) setReplaying(false);
      }
    })();
  };

  const shot = async () => {
    const canvas = canvasRef.current;
    if (!canvas?.width) return;
    try {
      if (await api.deviceConsole('saveShot', { data: canvas.toDataURL('image/png') })) log('截图已保存');
    } catch (e) {
      log(`截图保存失败：${message(e)}`, true);
    }
  };

  const [askNote, setAskNote] = React.useState('');
  const [answering, setAnswering] = React.useState(false);
  const ask = agent?.ask;
  React.useEffect(() => setAskNote(''), [ask?.id]);
  const answer = async (approved: boolean) => {
    if (!agent || !ask || answering) return;
    setAnswering(true);
    try {
      await api.deviceConsole('answerAgent', { device: deviceId, id: ask.id, approved, note: askNote.trim() });
      log(ask.kind === 'handoff' ? `已交还给 ${agent.agent}` : `${approved ? '已允许' : '已拒绝'}：${ask.text}`);
      setClientTask((t) => (t ? { ...t, ask: undefined } : t));
    } catch (e) {
      log(`回应失败：${message(e)}`, true);
    } finally {
      setAnswering(false);
    }
  };

  const stopAgent = async () => {
    if (!agent) return;
    try {
      await api.deviceConsole('stopAgent', { device: deviceId, generation: agent?.generation });
      log(`已停止 ${agent.agent}`);
    } catch (e) {
      log(`停止失败：${message(e)}`, true);
    }
  };

  const install = async (op: string) => {
    if (!deviceId || installing) return;
    if (op === 'retryCheck') { refreshProbe(); return; }
    setInstalling(op);
    setSetupError('');
    setSetupLine('');
    setPanel('');
    try {
      if (op === 'mountLocalDiskImage') {
        const folder = await api.chooseDirectory();
        if (!folder || deviceRef.current !== deviceId) return;
        await api.deviceConsole(op, { device: deviceId, folder });
      } else {
        await api.deviceConsole(op, { device: deviceId });
      }
      if (deviceRef.current === deviceId) {
        refreshProbe();
        if (op === 'startHelper' || op === 'installHelper') setProbe({ id: deviceId, step: 'ready' });
      }
    } catch (e) {
      if (deviceRef.current === deviceId) setSetupError(message(e));
    } finally {
      setInstalling('');
    }
  };
  // Start an installed helper once on entry. If iOS refuses, let the user retry after acting on the phone.
  const attemptedStart = React.useRef('');
  React.useEffect(() => {
    if (!shouldProbe || view !== 'guide' || nativeStep !== 'start_helper') {
      attemptedStart.current = '';
      return;
    }
    if (!setupError && !installing && attemptedStart.current !== deviceId) {
      attemptedStart.current = deviceId;
      void install('startHelper');
    }
  }, [deviceId, nativeStep, installing, setupError, view, shouldProbe]);
  React.useEffect(() => { setSetupError(''); }, [deviceId]);

  const recoveryNote = (setupError || (installing && platform !== 'ios' && installing !== 'pairAndroid' && installing !== 'connectAndroid' && !installing.startsWith('qrAndroid'))) && (
    <p className="tp-step-detail" role={setupError ? 'alert' : 'status'}>
      {setupError || setupLine || '正在配置设备…'}
    </p>
  );

  const submitAndroidPair = async () => {
    const address = pairAddr.trim();
    const code = pairCode.trim();
    if (!address || !code || installing) return;
    setInstalling('pairAndroid');
    setSetupError('');
    setSetupLine('');
    try {
      const res = (await api.deviceConsole('pairAndroid', { address, code })) as { host?: string } | null;
      const host = res?.host || address.replace(/:[^:]*$/, '');
      if (host && (!connectAddr.trim() || !connectAddr.trim().startsWith(`${host}:`))) {
        setConnectAddr(`${host}:`);
      }
      setWifiStep('connect');
    } catch (e) {
      setSetupError(message(e));
    } finally {
      setInstalling('');
      setSetupLine('');
    }
  };

  // Android 11 起才有「无线调试」的扫码入口。系统版本未知时保留入口，交给用户判断。
  const qrSupported = !device?.os || Number.parseInt(device.os, 10) >= 11;
  // 扫码是默认配对方式。切到配对码后保持用户的选择，直到再次进入无线调试。
  const [pairMode, setPairMode] = React.useState<'qr' | 'code'>('qr');
  const showQr = qrSupported && pairMode === 'qr';
  React.useEffect(() => {
    // 离开当前扫码步骤就丢掉等待，未完成的进度不能占住后续操作。
    qrPairing.current = '';
    setQr(null);
    setInstalling((prev) => (prev.startsWith('qrAndroid') ? '' : prev));
  }, [view, platform, androidMode, wifiStep]);
  const startAndroidQr = async () => {
    if (installing) return;
    setInstalling('qrAndroidStart');
    setSetupError('');
    setSetupLine('');
    let pairing = '';
    try {
      // 先取二维码，再单独等待手机确认；两步之间界面保持可用。
      const issued = (await api.deviceConsole('pairAndroidQrStart', { device: deviceId })) as {
        pairing: string;
        image: string;
      };
      pairing = issued.pairing;
      qrPairing.current = pairing;
      setQr({ pairing: issued.pairing, image: issued.image });
      setInstalling('qrAndroidWait');
      const res = (await api.deviceConsole('pairAndroidQrWait', { pairing, device: deviceId })) as {
        id: string;
        devices: Device[];
        relay: string;
        mcp?: { command: string };
      };
      if (qrPairing.current !== pairing) return;
      setActiveRelay({ platform: 'android', url: res.relay });
      if (res.mcp) setMcp(res.mcp);
      setDevices(res.devices || []);
      setExclude(null);
      setPick(res.id);
    } catch (e) {
      if (pairing && qrPairing.current !== pairing) return;
      qrPairing.current = '';
      setQr(null);
      setSetupError(message(e));
    } finally {
      setInstalling((prev) => (prev.startsWith('qrAndroid') ? '' : prev));
      setSetupLine('');
    }
  };
  const usePairCode = () => {
    qrPairing.current = '';
    setQr(null);
    setSetupLine('');
    setInstalling((prev) => (prev.startsWith('qrAndroid') ? '' : prev));
    setPairMode('code');
  };
  const switchToQr = () => {
    setPairMode('qr');
    setSetupError('');
    void startAndroidQr();
  };

  const submitAndroidConnect = async () => {
    const address = connectAddr.trim();
    if (!address || installing) return;
    setInstalling('connectAndroid');
    setSetupError('');
    setSetupLine('');
    try {
      const res = (await api.deviceConsole('connectAndroid', { address })) as {
        id: string;
        devices: Device[];
        relay: string;
        mcp?: { command: string };
      };
      setActiveRelay({ platform: 'android', url: res.relay });
      if (res.mcp) setMcp(res.mcp);
      setDevices(res.devices || []);
      setExclude(null);
      setPick(res.id);
    } catch (e) {
      setSetupError(message(e));
    } finally {
      setInstalling('');
      setSetupLine('');
    }
  };

  // 配对新设备时，新设备一出现就固定下来。
  React.useEffect(() => {
    if (exclude && fresh[0]) {
      setPick(fresh[0].id);
      setExclude(null);
    }
  }, [exclude, fresh]);

  // 重启手机后等它重新出现并能读到状态，再回到正常流程。
  const rebootStarted = React.useRef(0);
  React.useEffect(() => {
    if (!rebooting) return;
    if (!rebootStarted.current) rebootStarted.current = Date.now();
    const elapsed = Date.now() - rebootStarted.current;
    const back = probe?.id === rebooting && probe.step && probe.step !== 'unknown' && elapsed > 20000;
    if (back || elapsed > 240000) {
      rebootStarted.current = 0;
      setRebooting('');
      if (!back) setSetupError('手机重启后没有重新连接。请解锁手机并检查数据线，再从设备菜单选择这台手机。');
    }
  }, [rebooting, probe, devices]);

  const goBack = () => {
    setPanel('');
    if (view !== 'choose') {
      setExclude(null);
      setSetupError('');
      setNotice('');
      setView('choose');
      return;
    }
    setExpanded(false);
  };
  const open = () => {
    setExpanded(true);
    setView('choose');
    setProbe(null);
    setSetupError('');
  };
  const ensureService = (p: Platform) => {
    if (!relay || p !== platform) void start('start', p);
  };
  const choosePlatform = (p: Platform) => {
    ensureService(p);
    setPlatform(p);
    if (p === 'android') setAndroidMode('usb');
    setPick('');
    setExclude(null);
    setSetupError('');
    setView('guide');
  };
  const selectDevice = (d: Device) => {
    const p: Platform = d.platform === 'android' ? 'android' : 'ios';
    ensureService(p);
    setPanel('');
    setExclude(null);
    setPlatform(p);
    if (p === 'android') {
      if (d.endpoint) setConnectAddr(d.endpoint);
      if (d.state !== 'online' && d.connection === 'wifi') {
        setAndroidMode('wifi');
        setWifiStep('connect');
      } else {
        setAndroidMode('usb');
      }
    }
    setPick(d.id);
    setSetupError('');
    setNotice('');
    if (d.id !== deviceId || view === 'choose') setView('guide');
  };
  const pairNew = (p: Platform) => {
    ensureService(p);
    setPanel('');
    setPlatform(p);
    if (p === 'android') {
      setAndroidMode('usb');
      setWifiStep('pair');
    }
    setPick('');
    setExclude(devices.filter((d) => d.platform === p).map((d) => d.id));
    setSetupError('');
    setView('guide');
  };
  const restartPicture = async () => {
    if (!deviceId || installing) return;
    if (platform === 'android') {
      reconnectStream();
      return;
    }
    setInstalling('restartHelper');
    setNotice('');
    try {
      await api.deviceConsole('restartHelper', { device: deviceId });
      log('已重启 XwX Phone');
      reconnectStream();
    } catch (e) {
      setNotice(message(e));
      log(message(e), true);
    } finally {
      setInstalling('');
    }
  };
  const rebootPhone = async () => {
    if (!deviceId || installing) return;
    setInstalling('rebootDevice');
    setNotice('');
    try {
      await api.deviceConsole('rebootDevice', { device: deviceId });
      rebootStarted.current = 0;
      setPick(deviceId);
      setRebooting(deviceId);
      setProbe(null);
      setView('guide');
    } catch (e) {
      setNotice(message(e));
    } finally {
      setInstalling('');
    }
  };

  // ---------- 渲染 ----------
  if (!expanded)
    return (
      <button type="button" className="tp-card" onClick={open}>
        <span className="tp-art" aria-hidden="true">
          <i className="monitor" />
          <i className="handheld" />
        </span>
        <span className="tp-card-name">
          真机调试
        </span>
      </button>
    );

  const backLabel = view === 'choose' ? '返回工具' : '返回真机调试';
  const back = (
    <button type="button" className="tp-back" aria-label={backLabel} title={backLabel} onClick={goBack}>
      <ChevronLeft />
    </button>
  );
  const serviceErrorNote = serviceError && (
    <div className="tp-service" data-error="true" role="alert">
      <span>{serviceError}</span>
      <button type="button" className="tp-mini" onClick={() => void start(relay ? 'restart' : 'start', platform)}>
        <RotateCw />
        重试
      </button>
    </div>
  );

  // 左上角设备名：在引导页或画面页中可随时切换设备或配对新设备。
  const known = devices
    .filter((d) => d.platform === 'ios' || d.platform === 'android')
    .sort((a, b) => {
      const rank = (s: string) => (s === 'online' ? 0 : s === 'offline' || s === 'disconnected' ? 2 : 1);
      return rank(a.state) - rank(b.state);
    });
  const hasDevices = known.length > 0;
  const title = view === 'choose' ? '真机调试' : exclude ? '配对新设备' : device ? device.name || device.model : platform === 'ios' ? '连接 Apple 设备' : '连接 Android 设备';
  const switcher = (
    <Menu.Root onOpenChange={(open) => open && relay && void refreshDevices().catch(() => {})}>
      <Menu.Trigger type="button" className="tp-switch" aria-label="切换设备">
        <span>{title}</span>
        <ChevronDown />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner className="tp-switch-positioner" side="bottom" align="start" sideOffset={6}>
          <Menu.Popup className="tp-switch-menu">
            {known.length > 0 && (
              <Menu.Group>
                <Menu.GroupLabel className="tp-switch-label">设备</Menu.GroupLabel>
                {known.map((d) => (
                  <Menu.Item key={d.id} className="tp-switch-item" onClick={() => selectDevice(d)}>
                    {d.platform === 'ios' ? <TabletSmartphone /> : <Smartphone />}
                    <span className="tp-switch-text">
                      <b>{d.name || d.model}</b>
                      <small>{deviceStatus(d)}</small>
                    </span>
                    {d.id === deviceId && view !== 'choose' && !exclude && <Check className="tp-switch-check" />}
                  </Menu.Item>
                ))}
              </Menu.Group>
            )}
            <Menu.Item className="tp-switch-item" onClick={() => pairNew('ios')}>
                <Plus />
                <span className="tp-switch-text"><b>配对新的 iPhone / iPad</b></span>
            </Menu.Item>
            <Menu.Item className="tp-switch-item" onClick={() => pairNew('android')}>
              <Plus />
              <span className="tp-switch-text"><b>连接新的 Android 设备</b></span>
            </Menu.Item>
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );

  if (view === 'choose' || view === 'guide' || !device) {
    const hasPairedFor = (p: Platform) =>
      known.some((d) => d.platform === p && (d.state === 'online' || d.state === 'offline'));
    const options = (
      <div className="tp-options">
        <button
          type="button"
          className="tp-option"
          onClick={() => (hasPairedFor('ios') ? pairNew('ios') : choosePlatform('ios'))}
        >
          <span className="tp-option-icon" aria-hidden="true">
            <AppleGlyph />
          </span>
          <b>
            iPhone / iPad
          </b>
        </button>
        <button
          type="button"
          className="tp-option"
          onClick={() => (hasPairedFor('android') ? pairNew('android') : choosePlatform('android'))}
        >
          <span className="tp-option-icon" aria-hidden="true">
            <AndroidGlyph />
          </span>
          <b>Android</b>
        </button>
      </div>
    );
    const connectMenu = (
      <Menu.Root>
        <Menu.Trigger type="button" className="btn control-small tp-add-trigger">
          <Plus aria-hidden="true" />
          <span>连接设备</span>
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner className="conversation-header-menu-positioner" align="end" sideOffset={6}>
            <Menu.Popup className="conversation-header-menu provider-menu tp-add-menu">
              <Menu.Item
                className="conversation-header-menu-item tp-add-item"
                      onClick={() => (hasPairedFor('ios') ? pairNew('ios') : choosePlatform('ios'))}
              >
                <span className="tp-add-item-ic"><AppleGlyph /></span>
                <span>iPhone / iPad</span>
              </Menu.Item>
              <Menu.Item
                className="conversation-header-menu-item tp-add-item"
                onClick={() => (hasPairedFor('android') ? pairNew('android') : choosePlatform('android'))}
              >
                <span className="tp-add-item-ic"><AndroidGlyph /></span>
                <span>Android</span>
              </Menu.Item>
            </Menu.Popup>
          </Menu.Positioner>
        </Menu.Portal>
      </Menu.Root>
    );
    return (
      <div className="tp-root" data-view={view}>
        <header className="tp-head">
          {back}
          {view === 'choose' ? <h1 className="tp-head-title">真机调试</h1> : switcher}
          {view === 'choose' && hasDevices && <div className="tp-head-actions">{connectMenu}</div>}
        </header>
        {view === 'choose' ? (
          <div className="tp-choose" data-has-devices={hasDevices ? 'true' : undefined}>
            {hasDevices ? (
              <section className="tp-known" aria-label="已发现的设备">
                <div className="tp-known-list">
                  {known.map((d) => {
                    const sub = deviceSubtitle(d);
                    const status = deviceStatus(d);
                    const online = d.state === 'online';
                    return (
                      <div key={d.id} className="tp-known-item" data-online={online ? 'true' : undefined}>
                        <button type="button" className="tp-known-row" onClick={() => selectDevice(d)}>
                          <span className="tp-known-icon" aria-hidden="true">
                            {d.platform === 'ios' ? <TabletSmartphone /> : <Smartphone />}
                          </span>
                          <span className="tp-known-main">
                            <b className="tp-known-name">{d.name || d.model}</b>
                            {(sub.os || sub.detail) && (
                              <span className="tp-known-meta">
                                {sub.os && <span>{sub.os}</span>}
                                {sub.detail && (
                                  <span className={sub.mono ? 'tp-known-endpoint' : undefined}>{sub.detail}</span>
                                )}
                              </span>
                            )}
                          </span>
                          {online && (
                            <span className="tp-known-signal" title={status} aria-label={status}>
                              <SignalGlyph connection={d.connection} />
                            </span>
                          )}
                        </button>
                        {canRemove(d) && (
                          <Menu.Root>
                            <Menu.Trigger type="button" className="tp-known-more" aria-label={`${d.name || d.model} 的更多操作`}
                              disabled={!!removing || !!installing}>
                              {removing === d.id ? <LoaderCircle className="tp-spin" /> : <Ellipsis />}
                            </Menu.Trigger>
                            <Menu.Portal>
                              <Menu.Positioner className="conversation-header-menu-positioner" align="end" sideOffset={4}>
                                <Menu.Popup className="conversation-header-menu provider-menu">
                                  <Menu.Item className="conversation-header-menu-item tp-remove-item" onClick={() => void removeDevice(d)}>
                                    <Trash2 size={15} aria-hidden="true" />移除设备
                                  </Menu.Item>
                                </Menu.Popup>
                              </Menu.Positioner>
                            </Menu.Portal>
                          </Menu.Root>
                        )}
                      </div>
                    );
                  })}
                </div>
              </section>
            ) : (
              <div className="tp-empty">
                {options}
              </div>
            )}
            {serviceErrorNote}
          </div>
        ) : (
          <section className="tp-guide" aria-label={platform === 'ios' ? '连接 Apple 设备' : '连接 Android 设备'}>
            {platform === 'android' && !serviceError && (
              <div className="tp-guide-mode">
                <SegmentedControl
                  label="Android 连接方式"
                  value={androidMode}
                  disabled={!!installing && installing !== 'qrAndroidWait'}
                  options={[
                    { value: 'usb', label: 'USB 连接' },
                    { value: 'wifi', label: '无线调试' },
                  ]}
                  onValueChange={(next) => {
                    setSetupError('');
                    setAndroidMode(next);
                    if (next === 'wifi') {
                      setPairMode('qr');
                      setWifiStep(device?.endpoint ? 'connect' : 'pair');
                      if (device?.endpoint && !connectAddr) setConnectAddr(device.endpoint);
                    }
                  }}
                />
              </div>
            )}
            <ol className="tp-steps">
              {guide.steps.map((name, i) => {
                const state = i < guide.now ? 'done' : i === guide.now ? 'now' : 'waiting';
                const stepLoading =
                  state === 'now' &&
                  !serviceError &&
                  !setupError &&
                  !trustError &&
                  (starting ||
                    checking ||
                    installing === 'pairAndroid' ||
                    installing === 'connectAndroid' ||
                    installing === 'qrAndroidStart' ||
                    installing === 'qrAndroidWait' ||
                    (!installing &&
                      (guide.action === 'requestUsbTrust' ||
                        ['preparing', 'no_disk_image', 'disk_image'].includes(nativeStep))));
                const hintText = starting && !serviceError && !device && (platform !== 'android' || androidMode === 'usb') ? setupLine || '正在准备设备连接…' : guide.hint;
                return (
                  <li key={name} data-state={state} data-busy={stepLoading ? 'true' : undefined} aria-current={state === 'now' ? 'step' : undefined}>
                    <span className="dot">
                      {state === 'done' ? <Check /> : stepLoading ? <LoaderCircle className="tp-spin" aria-hidden="true" /> : i + 1}
                    </span>
                    {state === 'now' ? <h2>{name}</h2> : <span className="tp-step-name">{name}</span>}
                    {state === 'now' && (
                      <div className="tp-step-body">
                        <p className="tp-step-hint">
                          {platform === 'android' && androidMode === 'wifi' && wifiStep === 'pair' && showQr
                            ? '在手机的「无线调试」页选择「使用二维码配对设备」。'
                            : hintText}
                        </p>
                        {platform === 'android' && androidMode === 'usb' && guide.now === 0 && (
                          <details className="tp-pair-help">
                            <summary>找不到开发者选项？</summary>
                            <p>在设置中打开下列项目，连续轻点版本号 7 次，再搜索「USB 调试」。不同系统版本的菜单名称可能略有差异。</p>
                            <dl>
                              <dt>小米 / Redmi</dt><dd>我的设备 → OS 版本或 MIUI 版本</dd>
                              <dt>OPPO / 一加 / realme</dt><dd>关于本机 → 版本信息 → 版本号</dd>
                              <dt>vivo / iQOO</dt><dd>关于手机 → 软件信息 → 软件版本号</dd>
                              <dt>华为 / 荣耀</dt><dd>关于手机 → 版本号</dd>
                              <dt>三星</dt><dd>关于手机 → 软件信息 → 编译编号</dd>
                              <dt>Pixel 及其他</dt><dd>关于手机 → 版本号</dd>
                            </dl>
                          </details>
                        )}
                        {platform === 'android' && androidMode === 'wifi' && !serviceError && (
                          wifiStep === 'pair' ? (
                            <>
                            {qr && (
                              <div className="tp-qr">
                                <img
                                  className="tp-qr-image"
                                  alt="无线调试配对二维码"
                                  src={qr.image}
                                />
                                <p>正在等待手机确认…</p>
                              </div>
                            )}
                            {!showQr && (
                            <div className="tp-wifi-fields">
                              <label className="tp-wifi-field tp-wifi-addr">
                                <span>配对地址</span>
                                <input
                                  type="text"
                                  className="txt-input tp-wifi-input"
                                  value={pairAddr}
                                  placeholder="如 192.168.1.20:38912"
                                  aria-label="配对地址"
                                  disabled={!!installing}
                                  onChange={(e) => setPairAddr(e.target.value)}
                                  onKeyDown={(e) => {
                                    if (e.key === 'Enter') {
                                      e.preventDefault();
                                      void submitAndroidPair();
                                    }
                                  }}
                                />
                              </label>
                              <label className="tp-wifi-field tp-wifi-code">
                                <span>6 位配对码</span>
                                <input
                                  type="text"
                                  className="txt-input tp-wifi-input"
                                  inputMode="numeric"
                                  maxLength={6}
                                  value={pairCode}
                                  placeholder="6 位数字"
                                  aria-label="6 位配对码"
                                  disabled={!!installing}
                                  onChange={(e) => setPairCode(e.target.value)}
                                  onKeyDown={(e) => {
                                    if (e.key === 'Enter') {
                                      e.preventDefault();
                                      void submitAndroidPair();
                                    }
                                  }}
                                />
                              </label>
                            </div>
                            )}
                            </>
                          ) : (
                            <div className="tp-wifi-fields">
                              <label className="tp-wifi-field tp-wifi-addr">
                                <span>连接地址</span>
                                <input
                                  type="text"
                                  className="txt-input tp-wifi-input"
                                  value={connectAddr}
                                  placeholder="如 192.168.1.20:41567"
                                  aria-label="连接地址"
                                  disabled={!!installing}
                                  onChange={(e) => setConnectAddr(e.target.value)}
                                  onKeyDown={(e) => {
                                    if (e.key === 'Enter') {
                                      e.preventDefault();
                                      void submitAndroidConnect();
                                    }
                                  }}
                                />
                              </label>
                            </div>
                          )
                        )}
                        {starting && !serviceError && !!device && setupLine && <p className="tp-step-detail" role="status">{setupLine}</p>}
                        {serviceError && <p className="tp-step-detail tp-service" data-error="true" role="alert">{serviceError}</p>}
                        {nativeStep === 'unknown' && !setupError && <p className="tp-step-detail">{probe?.error}</p>}
                        {requestingTrust && trustError && <p className="tp-step-detail" role="alert">{trustError}</p>}
                        {recoveryNote}
                        <div className="tp-guide-actions">
                          {serviceError && (
                            <Button type="button" variant="default" size="sm" onClick={() => void start(relay ? 'restart' : 'start', platform)}>
                              <RotateCw />
                              重试
                            </Button>
                          )}
                          {!serviceError && platform === 'android' && androidMode === 'wifi' && wifiStep === 'pair' && (
                            <>
                              {showQr && !qr && (
                                <Button
                                  type="button"
                                  variant="default"
                                  size="sm"
                                  disabled={!!installing}
                                  onClick={() => void startAndroidQr()}
                                >
                                  {installing === 'qrAndroidStart' ? <LoaderCircle className="tp-spin" /> : <QrCode />}
                                  生成二维码
                                </Button>
                              )}
                              {!showQr && (
                                <Button
                                  type="button"
                                  variant="default"
                                  size="sm"
                                  disabled={!!installing || !pairAddr.trim() || !pairCode.trim()}
                                  onClick={() => void submitAndroidPair()}
                                >
                                  {installing === 'pairAndroid' ? '正在配对' : '配对'}
                                </Button>
                              )}
                              {showQr ? (
                                <button type="button" className="tp-quiet-link" onClick={usePairCode}>
                                  使用配对码
                                </button>
                              ) : qrSupported && (
                                <button type="button" className="tp-quiet-link" disabled={!!installing} onClick={switchToQr}>
                                  扫码配对
                                </button>
                              )}
                              <button
                                type="button"
                                className="tp-quiet-link"
                                disabled={!!installing && installing !== 'qrAndroidWait'}
                                onClick={() => {
                                  setSetupError('');
                                  setPairMode('code');
                                  setWifiStep('connect');
                                }}
                              >
                                已经配对过？直接连接
                              </button>
                            </>
                          )}
                          {!serviceError && platform === 'android' && androidMode === 'wifi' && wifiStep === 'connect' && (
                            <>
                              <Button
                                type="button"
                                variant="default"
                                size="sm"
                                disabled={!!installing || !connectAddr.trim()}
                                onClick={() => void submitAndroidConnect()}
                              >
                                {installing === 'connectAndroid' ? '正在连接' : pick && device?.state === 'offline' ? '重新连接' : '连接设备'}
                              </Button>
                              <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                disabled={!!installing}
                                onClick={() => {
                                  setSetupError('');
                                  setPairMode('code');
                                  setWifiStep('pair');
                                }}
                              >
                                使用配对码
                              </Button>
                            </>
                          )}
                          {!serviceError && guide.action && guide.action !== 'requestUsbTrust' && (
                            <>
                              {guide.action === 'mountDiskImage' && (
                                <Button type="button" variant="outline" size="sm" disabled={!!installing} onClick={() => void install('mountLocalDiskImage')}>
                                  {installing === 'mountLocalDiskImage' ? '正在挂载' : '选择本机文件夹'}
                                </Button>
                              )}
                              <Button type="button" variant="default" size="sm" disabled={!!installing} onClick={() => void install(guide.action)}>
                                {installing === guide.action ? <LoaderCircle className="tp-spin" /> : null}
                                {guideActions[guide.action]?.[installing === guide.action ? 1 : 0]}
                              </Button>
                            </>
                          )}
                          {!serviceError && requestingTrust && trustError && (
                            <Button type="button" variant="default" size="sm" onClick={retryTrust}>重试连接</Button>
                          )}
                          {!serviceError && platform === 'ios' && !!deviceId && guide.action === 'startHelper' && !!setupError && (
                            <Button type="button" variant="outline" size="sm" disabled={!!installing} onClick={() => void rebootPhone()}>
                              {installing === 'rebootDevice' ? <LoaderCircle className="tp-spin" /> : <RotateCw />}
                              重启手机
                            </Button>
                          )}
                          {!serviceError && canSkipHelper && (
                            <Button
                              type="button"
                              variant="ghost"
                              size="sm"
                              className="tp-skip-helper"
                              disabled={!!installing}
                              onClick={() => {
                                setPick(deviceId);
                                setSkippedHelperId(deviceId);
                                setView('live');
                              }}
                            >
                              跳过
                            </Button>
                          )}
                        </div>
                      </div>
                    )}
                  </li>
                );
              })}
            </ol>
          </section>
        )}
      </div>
    );
  }

  const landscape = aspect > 1;
  const pictureFailed = !helperSkipped && (link === 'failed' || stalled);
  return (
    <div className="tp-root" data-view="live">
      <header className="tp-head">
        {back}
        {switcher}
        <span className="tp-head-sub">
          <span>{device.connection === 'wifi' ? '无线' : 'USB'}</span>
          {device.os && <span>{platform === 'ios' ? 'iOS' : 'Android'} {device.os}</span>}
        </span>
        <div className="tp-head-actions">
          <Button ref={clientTriggerRef} type="button" variant="ghost" size="sm" aria-haspopup="dialog" aria-expanded={sheet} onClick={() => setSheet(true)} disabled={!mcp}>
            <Link />
            接入客户端
          </Button>
        </div>
      </header>
      {serviceErrorNote}
      {recoveryNote}
      <div className="tp-device" data-mode="live">
        <div className="tp-stage">
          {agent && (
            <div className="tp-agent" role="status">
              <Bot />
              <span>
                {agent.agent} 正在操作{agent.title ? `：${agent.title}` : ''}
              </span>
              <button type="button" className="tp-mini" data-danger="true" onClick={() => void stopAgent()}>
                停止 AI
              </button>
            </div>
          )}
          <div className="tp-phone" data-landscape={landscape ? 'true' : undefined}>
            <div className="tp-screen" style={aspect ? { aspectRatio: String(aspect) } : undefined} data-blocked={blocked ? 'true' : undefined}>
              <canvas
                ref={canvasRef}
                aria-label="设备画面"
                title={coreGestures ? '双指缩放，或按住 Alt 上下拖动。长按后移动可拖放。' : undefined}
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
              {(helperSkipped || link !== 'live') && (
                <div className="tp-screen-note" data-failed={pictureFailed ? 'true' : undefined}>
                  {!!relay && !helperSkipped && !pictureFailed && <LoaderCircle className="tp-spin" />}
                  <span>
                    {helperSkipped
                      ? nativeStep === 'update_helper' ? '更新 XwX Phone 后即可控制设备' : '安装 XwX Phone 后即可控制设备'
                      : !relay ? '镜像未连接，可继续配置设备和接入客户端。'
                      : pictureFailed ? linkNote || '手机长时间没有发送画面。'
                      : linkNote || '正在读取画面'}
                  </span>
                  {notice && <span className="tp-screen-error" role="alert">{notice}</span>}
                  {helperSkipped && (
                    <button type="button" className="tp-primary" onClick={() => {
                      setSkippedHelperId('');
                      setView('guide');
                      void install('installHelper');
                    }}>{nativeStep === 'update_helper' ? '继续更新' : '继续安装'}</button>
                  )}
                  {pictureFailed && (
                    <div className="tp-screen-actions">
                      <button type="button" className="tp-primary" disabled={!!installing} onClick={() => void restartPicture()}>
                        {installing === 'restartHelper' ? <LoaderCircle className="tp-spin" /> : null}
                        {platform === 'android' ? '重试画面' : '重启 XwX Phone'}
                      </button>
                      {platform === 'ios' && (
                        <button type="button" className="tp-ghost" disabled={!!installing} onClick={() => void rebootPhone()}>
                          {installing === 'rebootDevice' ? '正在重启' : '重启手机'}
                        </button>
                      )}
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>
          <div className="tp-stage-row" ref={stageRowRef}>
            <div className="tp-controls">
              <button type="button" title="主屏幕" aria-label="主屏幕" disabled={blocked} onClick={home}>
                <House />
              </button>
              <button
                ref={inputTriggerRef}
                type="button"
                title="文本输入"
                aria-label="文本输入"
                aria-expanded={panel === 'input'}
                disabled={!!agent || helperSkipped || replaying}
                onClick={() => setPanel((p) => (p === 'input' ? '' : 'input'))}
              >
                <Keyboard />
              </button>
              <button
                type="button"
                title={recording ? '停止录制' : '操作录制'}
                aria-label={recording ? '停止录制' : '操作录制'}
                aria-pressed={recording}
                data-recording={recording ? 'true' : undefined}
                disabled={replaying || helperSkipped}
                onClick={() => void toggleRecording()}
              >
                {recording ? <Square /> : <Circle />}
              </button>
              <button type="button" title="截图" aria-label="截图" disabled={link !== 'live'} onClick={() => void shot()}>
                <Camera />
              </button>
              <button
                ref={moreTriggerRef}
                type="button"
                title="更多"
                aria-label="更多"
                aria-expanded={panel === 'more'}
                onClick={() => setPanel((p) => (p === 'more' ? '' : 'more'))}
              >
                <Ellipsis />
              </button>
            </div>
            {panel === 'input' && (
              <div className="tp-pop" role="dialog" aria-label="文本输入">
                <h4>文本输入</h4>
                <form onSubmit={(e) => void submitText(e)}>
                  <input
                    type="text"
                    autoFocus
                    value={text}
                    placeholder="发送到当前输入框"
                    aria-label="发送到手机的文本"
                    onKeyDown={onTextKeyDown}
                    onChange={(e) => {
                      historyIndexRef.current = -1;
                      setText(e.target.value);
                    }}
                  />
                  <button type="submit" className="tp-primary" disabled={sending || blocked || !text.trim()}>
                    {sending ? '发送中' : '发送'}
                  </button>
                </form>
                <label className="tp-check">
                  <input type="checkbox" checked={gm} onChange={(e) => setGm(e.target.checked)} />
                  GM 模式，发送时附加回车
                </label>
              </div>
            )}
            {panel === 'more' && (
              <div className="tp-pop tp-pop-menu" role="menu" aria-label="更多操作">
                <div className="tp-menu">
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => {
                      setPanel('');
                      void api.deviceConsole('openLogs').catch((e) => log(message(e), true, 'system'));
                    }}
                  >
                    <FolderOpen />
                    打开日志目录
                  </button>
                  <button
                    type="button"
                    role="menuitem"
                    data-danger="true"
                    onClick={() => {
                      setPanel('');
                      setView('choose');
                    }}
                  >
                    <Unlink />
                    断开连接
                  </button>
                  {canRemove(device) && (
                    <button
                      type="button"
                      role="menuitem"
                      data-danger="true"
                      disabled={!!removing}
                      onClick={() => {
                        setPanel('');
                        void removeDevice(device);
                      }}
                    >
                      <Trash2 />
                      移除设备
                    </button>
                  )}
                </div>
              </div>
            )}
          </div>
          <div className="tp-take-slot">
          {(recording || replaying || !!current) && (
            <div className="tp-take" data-state={recording ? 'recording' : replaying ? 'replaying' : 'ready'} role="status">
              {recording ? (
                <>
                  <span className="tp-take-dot" aria-hidden="true" />
                  <span className="tp-take-text">录制中<em>{recordSteps} 步</em><em>{seconds(recordElapsed)}</em></span>
                  <button type="button" className="tp-take-main" onClick={() => void toggleRecording()}>
                    <Square />
                    完成录制
                  </button>
                </>
              ) : replaying ? (
                <>
                  <LoaderCircle className="tp-spin" />
                  <span className="tp-take-text">正在回放<em>{playing?.name}</em><em>{replayStep}/{steps} 步</em></span>
                  <button type="button" className="tp-take-main" onClick={() => { stopReplay(); log('已停止回放'); }}>
                    <Square />
                    停止
                  </button>
                </>
              ) : (
                <>
                  <span className="tp-take-text">{current?.name}<em>{current ? takeSteps(current) : 0} 步</em><em>{seconds(current ? takeLength(current) : 0)}</em></span>
                  <button type="button" className="tp-take-main" disabled={blocked} onClick={() => replay(current)}>
                    <CirclePlay />
                    回放
                  </button>
                </>
              )}
            </div>
          )}
          </div>
        </div>
        <aside className="tp-log">
          {agent && ask && (
            <div className="tp-ask" role="alertdialog" aria-label={ask.kind === 'handoff' ? 'AI 请你操作手机' : 'AI 请求确认'}>
              <strong>{ask.kind === 'handoff' ? '请你在手机上完成' : `${agent.agent} 请求确认`}</strong>
              <p>{ask.text}</p>
              {ask.details && <p className="tp-ask-details">{ask.details}</p>}
              <input
                value={askNote}
                onChange={(e) => setAskNote(e.target.value)}
                placeholder="补充说明（可选）"
                aria-label="补充说明"
              />
              <div className="tp-ask-actions">
                {ask.kind === 'handoff' ? (
                  <button type="button" className="tp-mini" data-primary="true" disabled={answering} onClick={() => void answer(true)}>
                    完成，交还 AI
                  </button>
                ) : (
                  <>
                    <button type="button" className="tp-mini" disabled={answering} onClick={() => void answer(false)}>
                      拒绝
                    </button>
                    <button type="button" className="tp-mini" data-primary="true" disabled={answering} onClick={() => void answer(true)}>
                      允许
                    </button>
                  </>
                )}
              </div>
            </div>
          )}
          {takes.length > 0 && (
            <section className="tp-takes" aria-label="录制列表">
              <div className="tp-log-head">
                <strong>录制</strong>
                <span>{takes.length} 段</span>
              </div>
              <ul>
                {takes.map((t) => (
                  <li key={t.id} data-selected={t.id === current?.id ? 'true' : undefined}>
                    <button
                      type="button"
                      className="tp-take-play"
                      title={`回放${t.name}`}
                      aria-label={`回放${t.name}`}
                      disabled={blocked || recording}
                      onClick={() => replay(t)}
                    >
                      {replaying && playing?.id === t.id ? <LoaderCircle className="tp-spin" /> : <CirclePlay />}
                    </button>
                    {renaming === t.id ? (
                      <input
                        className="tp-take-name"
                        autoFocus
                        defaultValue={t.name}
                        aria-label="录制名称"
                        onFocus={(e) => e.currentTarget.select()}
                        onBlur={(e) => renameTake(t, e.currentTarget.value)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter') e.currentTarget.blur();
                          if (e.key === 'Escape') setRenaming('');
                        }}
                      />
                    ) : (
                      <button type="button" className="tp-take-row" onClick={() => setTakeId(t.id)} onDoubleClick={() => setRenaming(t.id)}>
                        <b>{t.name}</b>
                        <small>{takeSteps(t)} 步 {seconds(takeLength(t))}</small>
                      </button>
                    )}
                    <button type="button" className="tp-take-tool" title="重命名" aria-label={`重命名${t.name}`} onClick={() => setRenaming(t.id)}>
                      <Pencil />
                    </button>
                    <button
                      type="button"
                      className="tp-take-tool"
                      title="删除"
                      aria-label={`删除${t.name}`}
                      disabled={replaying && playing?.id === t.id}
                      onClick={() => removeTake(t)}
                    >
                      <Trash2 />
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          )}
          <div className="tp-log-head">
            <strong>操作日志</strong>
            <div className="tp-log-actions">
              <button
                type="button"
                className="tp-log-action"
                aria-label="打开日志目录"
                title="打开日志目录"
                onClick={() => void api.deviceConsole('openLogs').catch((e) => log(message(e), true, 'system'))}
              >
                <FolderOpen aria-hidden="true" />
              </button>
              {rows.length > 0 && (
                <button
                  type="button"
                  className="tp-log-action"
                  aria-label="清空日志"
                  title="清空当前日志视图"
                  onClick={() => setRows([])}
                >
                  <Trash2 aria-hidden="true" />
                </button>
              )}
            </div>
          </div>
          {rows.length ? (
            <ol>
              {rows.map((r) => (
                <li key={r.id} data-failed={r.failed ? 'true' : undefined} data-kind={r.kind || 'action'}>
                  <time>{r.time}</time>
                  {r.failed ? (
                    <button
                      type="button"
                      className="tp-log-copy"
                      title="点击复制报错内容"
                      onClick={() => {
                        void navigator.clipboard?.writeText(r.text).then(
                          () => showToast('已复制报错内容', 'success'),
                          () => showToast('复制失败', 'error'),
                        );
                      }}
                    >
                      {r.text}
                    </button>
                  ) : (
                    <span>{r.text}</span>
                  )}
                </li>
              ))}
            </ol>
          ) : (
            <p className="tp-log-empty">操作会记录在这里。</p>
          )}
        </aside>
      </div>
      {sheet && mcp && (
        <ClientLinks
          platform={platform}
          device={deviceId}
          deviceName={device.name || device.model || '当前设备'}
          onClose={() => {
            setSheet(false);
            requestAnimationFrame(() => clientTriggerRef.current?.focus());
          }}
          onLinked={(label, linked) => log(linked ? `已接入 ${label}` : `已从 ${label} 移除`, false, 'system')}
        />
      )}
    </div>
  );
}

/** 「接入客户端」：每个客户端一个开关，开启即写入它自己的 MCP 配置和使用说明。 */
function ClientLinks(props: {
  platform: Platform;
  device: string;
  deviceName: string;
  onClose: () => void;
  onLinked: (label: string, linked: boolean) => void;
}) {
  const { platform, device, deviceName, onClose, onLinked } = props;
  const { api, modelClients } = useBridge();
  const [rows, setRows] = React.useState<ClientLink[] | null>(null);
  const [error, setError] = React.useState('');
  const [busy, setBusy] = React.useState('');
  // 每行最多一句话：失败原因或刚完成时的生效提示。
  const [notes, setNotes] = React.useState<Record<string, { text: string; failed?: boolean }>>({});
  React.useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    document.addEventListener('keydown', onKeyDown, true);
    return () => document.removeEventListener('keydown', onKeyDown, true);
  }, [onClose]);
  React.useEffect(() => {
    let closed = false;
    api
      .deviceConsole('clientLinks', { platform, device })
      .then((list) => !closed && setRows(list as ClientLink[]))
      .catch((e) => !closed && setError(message(e)));
    return () => {
      closed = true;
    };
  }, [api, platform, device]);
  // 「客户端管理」中已添加的客户端排在前面。
  const managed = new Set<string>(modelClients || []);
  const list = (rows || []).slice().sort((a, b) => Number(!managed.has(a.client)) - Number(!managed.has(b.client)));
  const shown = list.filter((r) => r.found || r.state !== 'none');
  const toggle = async (row: ClientLink, linked: boolean) => {
    setBusy(row.id);
    setNotes((n) => ({ ...n, [row.id]: { text: '' } }));
    try {
      const result = (await api.deviceConsole('linkClient', { client: row.id, platform, device, linked })) as {
        hint: string;
        clients: ClientLink[];
      };
      setRows(result.clients);
      setNotes((n) => ({ ...n, [row.id]: { text: linked ? result.hint : '已移除' } }));
      onLinked(row.label, linked);
    } catch (e) {
      setNotes((n) => ({ ...n, [row.id]: { text: message(e), failed: true } }));
    } finally {
      setBusy('');
    }
  };
  const line = (row: ClientLink) => {
    const note = notes[row.id];
    if (note?.text) return note;
    if (row.state === 'other' || row.state === 'broken') return { text: row.note, failed: row.state === 'broken' };
    return null;
  };
  const item = (row: ClientLink) => {
    const note = line(row);
    return (
      <li key={row.id} data-state={row.state}>
        <span className="tp-link-icon">
          <ProviderIcon kind={row.icon as ProviderIconKind} />
        </span>
        <span className="tp-link-text">
          <b>{row.label}</b>
          {note && (
            <small data-failed={note.failed ? 'true' : undefined} title={row.settings}>
              {note.text}
            </small>
          )}
        </span>
        {busy === row.id && <LoaderCircle className="tp-spin tp-link-busy" />}
        <Switch
          aria-label={`接入 ${row.label}`}
          checked={row.state === 'linked'}
          disabled={!!busy || row.state === 'broken'}
          onCheckedChange={(on) => void toggle(row, on || row.state === 'other')}
        />
      </li>
    );
  };
  // 页面容器带有 contain: paint，弹层放到 body 下才能覆盖整个窗口。
  return createPortal(
    <div className="tp-sheet-layer" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="tp-sheet" role="dialog" aria-modal="true" aria-label="接入客户端">
        <div className="tp-sheet-head">
          <h2>接入客户端</h2>
          <Button type="button" variant="ghost" size="icon" className="tp-sheet-close" aria-label="关闭" onClick={onClose}>
            <X size={18} strokeWidth={1.6} aria-hidden="true" />
          </Button>
        </div>
        <p>打开开关后，客户端里的 AI 可以操作「{deviceName}」。</p>
        {error ? (
          <p className="tp-links-error" role="alert">{error}</p>
        ) : !rows ? (
          <p className="tp-links-empty"><LoaderCircle className="tp-spin" />正在检查本机客户端</p>
        ) : (
          <ul className="tp-links">
            {shown.length === 0 && <li className="tp-links-empty">本机未找到支持的客户端。</li>}
            {shown.map(item)}
          </ul>
        )}
      </div>
    </div>,
    document.body,
  );
}
