import * as React from 'react';
import { useScrollFadeRef } from '@/lib/usePageScroll';
import { Dialog } from '@base-ui/react/dialog';
import { InlineErrorNotice } from '@/components/ui/inline-error-notice';
import { Menu } from '@base-ui/react/menu';
import { Tooltip } from '@base-ui/react/tooltip';
import {
  Bot,
  Camera,
  Check,
  ChevronDown,
  ChevronLeft,
  Circle,
  CirclePlay,
  Download,
  Ellipsis,
  FolderOpen,
  House,
  Keyboard,
  Link,
  LoaderCircle,
  PanelRightClose,
  PanelRightOpen,
  Pause,
  Pencil,
  PictureInPicture2,
  Plus,
  QrCode,
  RotateCw,
  Smartphone,
  Square,
  TabletSmartphone,
  Trash2,
  Unlink,
  WifiOff,
  X,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { HoverTip } from '@/components/ui/help-label';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { useBridge } from '@/bridge/store';
import {
  ClientDistributionDialog,
  type ClientDistributionApplyResult,
  type ClientDistributionChange,
  type ClientDistributionItem,
} from './ClientDistributionDialog';
import { isDesktop } from '@/bridge/api';
import { openConfiguration, showToast } from '@/lib/toast';
import { animateFlipRect, animateSurfaceEnter, captureRect, type RectSnapshot } from '@/lib/motion';
import {
  computeFitScreenSize,
  resolveDeviceFrame,
  type DeviceDisplayMetrics,
} from './deviceFrame';
import {
  DevicePhoneFrame,
  MAX_STAGE_SCALE,
  MIN_STAGE_SCALE,
} from './DevicePhoneFrame';
import {
  cleanDeviceReason,
  deviceFingerDistance,
  parseIosMajor,
  parseIosVersion,
  pointerToDevicePoint,
  sameAgentTask,
  sameDeviceList,
  startDeviceVideoStream,
  type DeviceActiveTouch as ActiveTouch,
  type DeviceAgentTask as AgentTask,
  type DevicePoint as Point,
  type DeviceTouchCue as TouchCue,
} from './deviceStream';

/** 设备服务报告的一台手机。 */
interface Device {
  id: string;
  platform: string;
  osFamily?: string;
  harmonyOs?: string;
  apiVersion?: string;
  name: string;
  model: string;
  productType?: string;
  brand?: string;
  os: string;
  connection: string;
  endpoint?: string;
  state: string;
  setup: string;
  wirelessExpiresAt?: number;
}
type RowKind = 'action' | 'system';
interface Row {
  id: number;
  time: string;
  text: string;
  failed?: boolean;
  kind?: RowKind;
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
  if (action.op === 'back') return '返回上一级';
  if (action.op === 'zoom') return `双指缩放 ${Number(action.scale).toFixed(2)} 倍`;
  if (action.op === 'drag') return '长按拖动';
  if (action.op === 'input') {
    const value = String(action.text);
    return `输入 ${value}`;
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
const DEVICE_NAMES_KEY = 'xwxdeck.deviceNames.v1';
const STAGE_SCALE_KEY = 'xwxdeck.deviceStageScale.v1';
const LOG_COLLAPSED_KEY = 'xwxdeck.deviceLogCollapsed.v1';
const DEFAULT_HIDDEN_PAUSE_MS = 30_000;
const DEFAULT_IDLE_PAUSE_MS = 15 * 60_000;
const DEFAULT_STALL_MS = 12_000;
function loadStageScale(): number {
  try {
    const raw = Number.parseFloat(localStorage.getItem(STAGE_SCALE_KEY) || '');
    if (Number.isFinite(raw) && raw >= MIN_STAGE_SCALE && raw <= MAX_STAGE_SCALE) {
      return Math.round(raw * 100) / 100;
    }
  } catch { /* 忽略本地存储异常 */ }
  return 1;
}
function saveStageScale(scale: number) {
  try {
    if (Math.abs(scale - 1) < 0.005) localStorage.removeItem(STAGE_SCALE_KEY);
    else localStorage.setItem(STAGE_SCALE_KEY, String(Math.round(scale * 100) / 100));
  } catch { /* 忽略本地存储异常 */ }
}
function loadLogCollapsed(): boolean {
  try {
    return localStorage.getItem(LOG_COLLAPSED_KEY) === '1';
  } catch {
    return false;
  }
}
function saveLogCollapsed(collapsed: boolean) {
  try {
    if (collapsed) localStorage.setItem(LOG_COLLAPSED_KEY, '1');
    else localStorage.removeItem(LOG_COLLAPSED_KEY);
  } catch { /* 忽略本地存储异常 */ }
}
function deviceTimeouts(): { hiddenMs: number; idleMs: number; stallMs: number } {
  const custom = (globalThis as { __xwxDeviceTimeouts?: { hiddenMs?: number; idleMs?: number; stallMs?: number } }).__xwxDeviceTimeouts;
  return {
    hiddenMs: typeof custom?.hiddenMs === 'number' && custom.hiddenMs > 0 ? custom.hiddenMs : DEFAULT_HIDDEN_PAUSE_MS,
    idleMs: typeof custom?.idleMs === 'number' && custom.idleMs > 0 ? custom.idleMs : DEFAULT_IDLE_PAUSE_MS,
    stallMs: typeof custom?.stallMs === 'number' && custom.stallMs > 0 ? custom.stallMs : DEFAULT_STALL_MS,
  };
}
function loadDeviceNames(): Record<string, string> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(DEVICE_NAMES_KEY) || '{}');
    if (!value || typeof value !== 'object' || Array.isArray(value)) return {};
    const names: Record<string, string> = {};
    for (const [id, name] of Object.entries(value as Record<string, unknown>)) {
      if (typeof name === 'string' && name.trim()) names[id] = name.trim();
    }
    return names;
  } catch {
    return {};
  }
}
function saveDeviceNames(names: Record<string, string>) {
  try {
    localStorage.setItem(DEVICE_NAMES_KEY, JSON.stringify(names));
  } catch {
    // 忽略本地存储配额或隐私模式异常。
  }
}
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
  custom?: boolean;
};

type McpLaunchInfo = {
  entry: string;
  command: string;
  args: string[];
};

function canonicalManagedClient(id: string): string {
  if (id === 'claude-code' || id === 'claude-cli') return 'claude';
  if (id === 'codex-cli') return 'codex';
  if (id === 'cursor-cli') return 'cursor';
  if (id === 'openchamber') return 'opencode';
  return id;
}
type Platform = 'ios' | 'android' | 'harmony';
type LinkState = 'connecting' | 'live' | 'ended' | 'failed';

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const clock = () =>
  new Date().toLocaleTimeString('zh-CN', { hour12: false, hour: '2-digit', minute: '2-digit', second: '2-digit' });
let rowId = 0;
let cueId = 0;
const row = (text: string, failed = false, kind: RowKind = 'action'): Row => ({ id: ++rowId, time: clock(), text, failed, kind });

const ANDROID_DEV_PATHS: ReadonlyArray<readonly [string, string]> = [
  ['小米 / Redmi', '我的设备 → OS 版本或 MIUI 版本'],
  ['OPPO / 一加 / realme', '关于本机 → 版本信息 → 版本号'],
  ['vivo / iQOO', '关于手机 → 软件信息 → 软件版本号'],
  ['华为 / 荣耀', '关于手机 → 版本号'],
  ['三星', '关于手机 → 软件信息 → 编译编号'],
  ['Pixel 及其他', '关于手机 → 版本号'],
];

const HARMONY_DEV_PATHS: ReadonlyArray<readonly [string, string]> = [
  ['HarmonyOS 5 / 6 / 7', '设置 → 关于本机 → 连点「软件版本」7 次 → 系统 → 开发者选项 → 打开「USB 调试」'],
  ['HarmonyOS 2 / 3 / 4', '设置 → 关于手机 → 连点「版本号」7 次 → 系统和更新 → 开发者选项 → 打开「USB 调试」与「“仅充电”模式下允许 ADB 调试」'],
  ['OpenHarmony', '设置 → 关于设备 → 连点版本号 7 次 → 系统 → 开发者选项 → 打开「USB 调试」'],
];

/** Windows 上 iOS 27 起有视频画面流，更早的系统连续截图。 */
function iosVideoOnWindows(device: Device | undefined): boolean {
  return parseIosMajor(device?.os) >= 27;
}

/** Windows 上 iOS 15.0–17.3 通过开发者磁盘映像与 XwX Phone 控制，iOS 17.4 及以上免装应用。 */
function isWindowsLegacyIos(device: Device | undefined): boolean {
  if (!device || device.platform !== 'ios') return false;
  const parsed = parseIosVersion(device.os);
  if (!parsed) return false;
  const [major, minor] = parsed;
  return major >= 15 && (major < 17 || (major === 17 && minor < 4));
}

/** 把设备服务的准备步骤换成中文引导。返回当前步骤序号（从 0 开始）和提示。 */
function guideOf(device: Device | undefined, wireless = false) {
  const setup = device?.setup || '';
  const windows = document.documentElement.dataset.platform === 'win32';
  const phoneStep = setup === 'update_helper' || setup === 'update_helper_required'
    ? '更新 XwX Phone'
    : setup === 'start_helper'
      ? '启动 XwX Phone'
      : '安装 XwX Phone';
  const winLegacy =
    windows &&
    (isWindowsLegacyIos(device) ||
      ['install_helper', 'update_helper', 'update_helper_required', 'start_helper'].includes(setup));
  const winLegacyHasDevMode = !device?.os || parseIosMajor(device.os) >= 16;
  const steps = windows
    ? winLegacy
      ? winLegacyHasDevMode
        ? ['连接设备', '信任这台电脑', '开启开发者模式', '准备开发者磁盘映像', phoneStep]
        : ['连接设备', '信任这台电脑', '准备开发者磁盘映像', phoneStep]
      : ['连接设备', '信任这台电脑', '开启开发者模式', '准备开发者磁盘映像']
    : wireless
      ? ['配对无线设备', '开启开发者模式', phoneStep]
      : ['连接设备', '信任这台电脑', '开启开发者模式', phoneStep];
  const devIndex = steps.indexOf('开启开发者模式');
  const ddiIndex = steps.indexOf('准备开发者磁盘映像');
  const helperIndex = steps.length - 1;
  if (!device) {
    return {
      steps,
      now: 0,
      hint: windows
        ? '首次用 USB 连接并解锁 iOS 15.0 或更高版本的设备，按提示信任这台电脑。iOS 17.4 及以上免装应用，更早版本将自动引导安装 XwX Phone。'
        : '用 USB 数据线连接并解锁设备。首次信任后会自动开启无线连接，之后拔线也能继续使用。',
      action: '',
    };
  }

  if (windows && setup === 'no_disk_image') {
    return {
      steps,
      now: ddiIndex >= 0 ? ddiIndex : 3,
      hint: '可以使用本机映像文件夹，或从 DeveloperDiskImage 下载并校验第三方映像。',
      action: 'mountDiskImage',
    };
  }
  if (windows && setup === 'update') {
    const current = device.os ? `当前设备为 iOS ${device.os}，` : '';
    return {
      steps,
      now: 0,
      hint: `${current}Windows 真机调试需要 iOS 15.0 或更高版本。请升级系统后重试。`,
      action: 'retryCheck',
    };
  }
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
    return { steps, now: wireless ? 0 : 1, hint, action: setup !== 'passcode' ? 'pairDevice' : '' };
  }
  if (setup === 'developer_mode')
    return { steps, now: devIndex >= 0 ? devIndex : 2, hint: '在手机上打开「设置 → 隐私与安全性 → 开发者模式」。按提示重启，再解锁并确认开启。', action: '' };
  const helperStepActive = ['install_helper', 'update_helper', 'update_helper_required', 'start_helper'].includes(setup);
  const hints: Record<string, string> = {
    unlock: '解锁手机，电脑会继续准备。',
    preparing: '电脑正在准备测试组件，请稍候。',
    no_disk_image: '正在准备开发者磁盘映像。',
    disk_image: '开发者磁盘映像没有装载成功，正在重试。',
    disk_image_refused: '开发者磁盘映像版本过旧，需要更新的 Xcode。',
    install_helper: '选择已为此设备签名的 XwX Phone 或 WebDriverAgentRunner IPA 安装后，即可在电脑上点击手机画面、输入文字。',
    update_helper: '更新完成后会自动进入工作台。',
    start_helper: '启动后会自动进入工作台。',
    unknown: '读取设备状态失败。',
    update: '手机系统版本过低。',
    media_in_use: '手机正在使用相机或麦克风，结束后继续。',
    connection: '当前连接方式不可用，请改用数据线连接。',
  };
  return {
    steps,
    now: helperStepActive ? helperIndex : helperIndex,
    hint: hints[setup] || (device.state === 'online' ? '正在连接画面。' : '电脑正在准备设备，请稍候。'),
    action: ({ install_helper: 'installHelper', update_helper: 'installHelper', start_helper: 'startHelper', unknown: 'retryCheck' } as Record<string, string>)[setup] || '',
  };
}

const WIRELESS_WARN_WINDOW_SECS = 4 * 3600;

function formatRemainingTime(seconds: number): string {
  const totalMinutes = Math.max(1, Math.ceil(seconds / 60));
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (hours <= 0) return `${minutes} 分钟`;
  if (minutes === 0 || hours >= 6) return `${hours} 小时`;
  return `${hours} 小时 ${minutes} 分钟`;
}

type WirelessExpiry = {
  kind: 'active' | 'warning' | 'expired';
  ratio: number;
  help: string;
};

function wirelessExpiryOf(d: Device, nowSec: number): WirelessExpiry | null {
  if (d.connection !== 'wifi') return null;
  if (d.state === 'expired' || (typeof d.wirelessExpiresAt === 'number' && d.wirelessExpiresAt > 0 && d.wirelessExpiresAt <= nowSec)) {
    return {
      kind: 'expired',
      ratio: 0,
      help: '超过 24 小时未连接，无线配对已自动移除，点击可重新配对。',
    };
  }
  if (typeof d.wirelessExpiresAt === 'number' && d.wirelessExpiresAt > nowSec) {
    const remaining = d.wirelessExpiresAt - nowSec;
    const ratio = Math.min(1, Math.max(0, remaining / (24 * 3600)));
    if (remaining <= WIRELESS_WARN_WINDOW_SECS) {
      return {
        kind: 'warning',
        ratio,
        help: `剩余 ${formatRemainingTime(remaining)}，超过 24 小时未连接将自动移除无线配对，重新连接即可续期。`,
      };
    }
    return {
      kind: 'active',
      ratio,
      help: `${d.state === 'online' ? '' : '当前未在线，'}约 ${formatRemainingTime(remaining)}后未连接将自动移除无线配对，重新连接即可续期 24 小时。`,
    };
  }
  return {
    kind: 'active',
    ratio: 1,
    help: '无线配对 24 小时未连接将自动移除，重新连接即可续期。',
  };
}

function WirelessSignalIcon({ expiry }: { expiry: WirelessExpiry }): React.ReactElement {
  if (expiry.kind === 'expired') {
    return <WifiOff className="tp-signal-expired" aria-hidden="true" />;
  }
  if (expiry.kind === 'warning') {
    const r = 11;
    const c = 2 * Math.PI * r;
    const arc = Math.max(0.14, Math.min(0.32, expiry.ratio)) * c;
    return (
      <>
        <svg className="tp-expiry-ring" viewBox="0 0 26 26" aria-hidden="true">
          <circle className="tp-expiry-track" cx="13" cy="13" r={r} />
          <circle
            className="tp-expiry-arc"
            cx="13"
            cy="13"
            r={r}
            strokeDasharray={`${arc.toFixed(2)} ${c.toFixed(2)}`}
          />
        </svg>
        <SignalGlyph connection="wifi" />
      </>
    );
  }
  return <SignalGlyph connection="wifi" />;
}

/** 设备列表里的一句状态。 */
function deviceStatus(d: Device) {
  if (d.state === 'expired') return '无线配对已过期';
  if (d.state === 'online') return d.connection === 'wifi' ? '无线已连接' : 'USB 已连接';
  const labels: Record<string, string> = {
    trust: '等待信任',
    usb_trust: '等待信任',
    passcode: '需要输入锁屏密码',
    developer_mode: '需开启开发者模式',
    install_helper: '需安装 XwX Phone',
    update_helper: '有新版助手',
    update_helper_required: '需更新 XwX Phone',
    android_usb_trust: '等待授权',
    harmony_usb_trust: '等待授权',
    harmony_usb_denied: '授权未确认',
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

function HarmonyGlyph() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.3" strokeLinecap="round" aria-hidden="true">
      <circle cx="12" cy="10.2" r="6" />
      <path d="M7 20.2h10" />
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

function formatDeviceOs(d: Device): string | undefined {
  if (d.platform === 'ios') return d.os ? `iOS ${d.os}` : undefined;
  if (d.platform === 'harmony') {
    if (!d.os) return undefined;
    return d.os.startsWith('OpenHarmony') ? d.os : `HarmonyOS ${d.os}`;
  }
  if (d.harmonyOs) return `HarmonyOS ${d.harmonyOs}`;
  return d.os ? `Android ${d.os}` : undefined;
}

function deviceSubtitle(d: Device, customName?: string): { os?: string; detail?: string; mono?: boolean } {
  const os = formatDeviceOs(d);
  if ((d.platform === 'android' || d.platform === 'harmony') && d.endpoint) {
    return { os, detail: d.state === 'offline' ? `上次无线 ${d.endpoint}` : d.endpoint, mono: true };
  }
  const shown = customName || d.name;
  const fallbackDetail = d.model || d.name;
  if (fallbackDetail && shown && fallbackDetail !== shown) return { os, detail: fallbackDetail };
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
  const { api, runtime } = useBridge();
  const automaticUpdates = runtime?.automaticUpdates ?? true;
  const [view, setView] = React.useState<View>('choose');
  const [platform, setPlatform] = React.useState<Platform>(() => document.documentElement.dataset.platform === 'win32' ? 'android' : 'ios');
  const [androidMode, setAndroidMode] = React.useState<'usb' | 'wifi'>('usb');
  const [harmonyMode, setHarmonyMode] = React.useState<'usb' | 'wifi'>('usb');
  const [wifiStep, setWifiStep] = React.useState<'pair' | 'connect'>('pair');
  const [pairAddr, setPairAddr] = React.useState('');
  const [pairCode, setPairCode] = React.useState('');
  const [connectAddr, setConnectAddr] = React.useState('');
  const [harmonyConnectAddr, setHarmonyConnectAddr] = React.useState('');
  // 扫码分两步：先拿二维码，再等手机确认。编号用于丢弃过期的等待结果。
  const [qr, setQr] = React.useState<{ pairing: string; image: string } | null>(null);
  const qrPairing = React.useRef('');
  const [relays, setRelays] = React.useState<Partial<Record<Platform, string>>>({});
  const serviceRequest = React.useRef(0);
  const deviceListRevision = React.useRef(0);
  const [mcp, setMcp] = React.useState<{ command: string } | null>(null);
  const [devices, setDevices] = React.useState<Device[]>([]);
  const [customNames, setCustomNames] = React.useState<Record<string, string>>(() => loadDeviceNames());
  const [renameTarget, setRenameTarget] = React.useState<Device | null>(null);
  const displayNameOf = React.useCallback(
    (d?: Device) => (d ? customNames[d.id] || d.name || d.model : ''),
    [customNames],
  );
  const updateDeviceName = React.useCallback(
    (target: Device, raw: string) => {
      const trimmed = raw.trim();
      const original = target.name || target.model;
      const hadCustom = Boolean(customNames[target.id]);
      const next = { ...customNames };
      if (!trimmed || trimmed === original) {
        delete next[target.id];
        if (hadCustom) showToast('已恢复默认设备名称', 'success');
      } else if (next[target.id] !== trimmed) {
        next[target.id] = trimmed;
        showToast('已更新设备名称', 'success');
      }
      saveDeviceNames(next);
      setCustomNames(next);
      setRenameTarget(null);
    },
    [customNames],
  );
  const [pick, setPick] = React.useState('');
  const [connectedDevice, setConnectedDevice] = React.useState<Device>();
  const [iosMode, setIosMode] = React.useState<'usb' | 'wifi'>('usb');
  const [waitingDeviceHub, setWaitingDeviceHub] = React.useState(false);
  const [deviceHubAvailable, setDeviceHubAvailable] = React.useState(false);
  const [skippedHelperId, setSkippedHelperId] = React.useState('');
  const [dismissedUpdateId, setDismissedUpdateId] = React.useState('');
  const [starting, setStarting] = React.useState(false);
  const [serviceError, setServiceError] = React.useState('');
  const [setupLine, setSetupLine] = React.useState('');
  const [installing, setInstalling] = React.useState('');
  const [rows, setRows] = React.useState<Row[]>([]);
  const [link, setLink] = React.useState<LinkState>('connecting');
  const [linkNote, setLinkNote] = React.useState('');
  const [hasFrame, setHasFrame] = React.useState(false);
  const [control, setControl] = React.useState(false);
  const [frameSize, setFrameSize] = React.useState<{ width: number; height: number }>({ width: 0, height: 0 });
  const [displayMetrics, setDisplayMetrics] = React.useState<DeviceDisplayMetrics | null>(null);
  const [stageScale, setStageScale] = React.useState<number>(() => loadStageScale());
  const [logCollapsed, setLogCollapsed] = React.useState<boolean>(() => loadLogCollapsed());
  const [floatedDevice, setFloatedDevice] = React.useState('');
  const [floatBusy, setFloatBusy] = React.useState(false);
  const [stageViewport, setStageViewport] = React.useState<{ width: number; height: number }>({ width: 640, height: 520 });
  const [panel, setPanel] = React.useState<'' | 'input' | 'more'>('');
  const [text, setText] = React.useState('');
  const [sending, setSending] = React.useState(false);
  const [recording, setRecording] = React.useState(false);
  // 录制列表与所属设备放在同一个状态里，切换设备时不会把上一台的录制写给下一台。
  const takesScrollFadeRef = useScrollFadeRef('y');
  const logScrollFadeRef = useScrollFadeRef('y');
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
  const stageViewportRef = React.useRef<HTMLDivElement>(null);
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

  const windowsHost = document.documentElement.dataset.platform === 'win32';
  const candidates = devices.filter((d) =>
    platform === 'ios'
      ? d.platform === 'ios'
      : platform === 'harmony'
        ? d.platform === 'harmony' || d.osFamily === 'harmony'
        : d.platform === 'android',
  );
  // 「配对新设备」时忽略已有设备，等待新接入的那一台。
  const [exclude, setExclude] = React.useState<string[] | null>(null);
  const iosWireless = !windowsHost && platform === 'ios' && iosMode === 'wifi';
  const fresh = candidates.filter((d) => !exclude?.includes(d.id) && (!iosWireless || d.connection === 'wifi'));
  const device = pick ? candidates.find((d) => d.id === pick) || (connectedDevice?.id === pick ? connectedDevice : undefined) : fresh.find((d) => d.state === 'online') || fresh[0];
  const deviceId = device?.id || '';
  const devicePlatform: Platform =
    device?.platform === 'harmony'
      ? 'harmony'
      : device?.platform === 'android'
        ? 'android'
        : device?.platform === 'ios'
          ? 'ios'
          : platform;
  const relay = relays[devicePlatform] || '';
  const [probe, setProbe] = React.useState<{ id: string; step: string; error?: string } | null>(null);
  const [probeVersion, refreshProbe] = React.useReducer((version: number) => version + 1, 0);
  const [setupError, setSetupError] = React.useState('');
  const [removing, setRemoving] = React.useState('');
  const canRemove = (d?: Device) =>
    !!d && (d.platform === 'ios' || d.connection === 'wifi' || d.state === 'offline' || d.state === 'expired');
  const removeDevice = async (target: Device) => {
    if (removing === target.id) return;
    setRemoving(target.id);
    setInstalling('');
    // 先释放当前会话，避免画面流重连与移除流程互相占用助手锁。
    if (connectedDevice?.id === target.id) setConnectedDevice(undefined);
    try {
      const res = (await api.deviceConsole('removeDevice', { device: target.id, platform: target.platform })) as {
        devices?: Device[];
        warning?: string;
      };
      deviceListRevision.current += 1;
      if (Array.isArray(res?.devices)) setDevices(res.devices);
      else setDevices(current => current.filter(d => d.id !== target.id));
      setCustomNames((prev) => {
        if (!prev[target.id]) return prev;
        const next = { ...prev };
        delete next[target.id];
        saveDeviceNames(next);
        return next;
      });
      if (target.id === deviceId || target.id === pick) {
        setPick('');
        setExclude(null);
        setSetupError('');
        setView('choose');
      }
      if (res?.warning) showToast(res.warning, 'info');
      void refreshDevices().catch(() => {});
    } catch (e) {
      showToast(message(e), 'error');
      log(message(e), true, 'system');
    } finally {
      setRemoving('');
    }
  };
  const shouldProbe = active && expanded && view !== 'choose' && devicePlatform === 'ios' && !!deviceId;
  React.useEffect(() => {
    if (!shouldProbe || installing) return;
    let disposed = false;
    let timer = 0;
    async function check() {
      try {
        const step = await api.deviceConsole('iosSetup', { device: deviceId });
        const nextStep = typeof step === 'string' ? step : '';
        if (!disposed) {
          setProbe((prev) =>
            prev?.id === deviceId && prev.step === nextStep && prev.error === undefined
              ? prev
              : { id: deviceId, step: nextStep },
          );
        }
      } catch (error) {
        const errText = message(error);
        if (!disposed) {
          setProbe((prev) =>
            prev?.id === deviceId && prev.step === 'unknown' && prev.error === errText
              ? prev
              : { id: deviceId, step: 'unknown', error: errText },
          );
        }
      } finally {
        if (!disposed) timer = window.setTimeout(() => void check(), 6000);
      }
    }
    void check();
    return () => { disposed = true; window.clearTimeout(timer); };
  }, [api, deviceId, shouldProbe, installing, probeVersion]);
  const nativeStep = probe?.id === deviceId && shouldProbe ? probe?.step : '';
  // 已配对并安装过助手的设备直接进入工作台，不在首次配对引导里启动或更新。
  const helperUpdateOptional = devicePlatform === 'ios' && nativeStep === 'update_helper';
  const helperUpdateRequired = devicePlatform === 'ios' && nativeStep === 'update_helper_required';
  const helperNeedsUpdate = helperUpdateOptional || helperUpdateRequired;
  const helperLiveStep = devicePlatform === 'ios' && (nativeStep === 'start_helper' || helperNeedsUpdate);
  const needsSetup = !!nativeStep && nativeStep !== 'ready' && !helperLiveStep;
  const checking = shouldProbe && probe?.id !== deviceId;
  const inPlaceHelperOp = installing === 'startHelper' || installing === 'installHelper';
  const workbenchReady =
    (devicePlatform === 'ios' || !!relay) &&
    !checking &&
    !needsSetup &&
    (device?.state === 'online' || nativeStep === 'ready' || helperLiveStep);
  const [autoUpdateSettledId, setAutoUpdateSettledId] = React.useState('');
  const helperAutoUpdating =
    view === 'live' &&
    helperNeedsUpdate &&
    automaticUpdates &&
    !setupError &&
    autoUpdateSettledId !== deviceId;
  const helperBlockedInWorkbench =
    devicePlatform === 'ios' &&
    (nativeStep === 'start_helper' ||
      inPlaceHelperOp ||
      helperUpdateRequired ||
      helperAutoUpdating ||
      (helperUpdateOptional && !!setupError));
  const ready = workbenchReady && !helperBlockedInWorkbench && !installing;
  const baseGuide = platform === 'harmony' ? (
    harmonyMode === 'wifi'
      ? {
          steps: ['连接无线设备'],
          now: 0,
          hint: pick && device?.state === 'offline'
            ? '核对手机「无线调试」页显示的 IP 地址和端口后重试。'
            : '在手机的开发者选项中打开「无线调试」，填写显示的 IP 地址和端口（支持 HarmonyOS 5 / 6 / 7 与 OpenHarmony）。',
          action: '',
        }
      : {
          steps: ['连接设备', '允许 USB 调试'],
          now: device?.state === 'unauthorized' ? 1 : 0,
          hint: device?.setup === 'harmony_usb_denied'
            ? '授权弹窗已超时或被取消。请解锁手机，点击下方「重试授权」后在手机上选择「始终允许」。'
            : device?.state === 'unauthorized'
              ? '解锁手机，在弹窗中勾选「始终允许」并轻点「允许」。授权后会自动继续。'
              : pick && device?.state === 'offline'
                ? '这台设备当前未连接。请插上 USB 数据线，或切换无线调试重新连接。'
                : '在手机的开发者选项中打开「USB 调试」，再用数据线连接电脑。支持 HarmonyOS 5 / 6 / 7 及旧版 2 / 3 / 4。',
          action: device?.platform === 'harmony' && device?.state === 'unauthorized' ? 'retryHarmonyAuth' : '',
        }
  ) : platform === 'android' ? (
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
  ) : iosWireless && !device ? {
    steps: ['配对无线设备', '开启开发者模式', '安装 XwX Phone'],
    now: 0,
    hint: !deviceHubAvailable
      ? '无线配对需要 Xcode 27 自带的 Device Hub。当前 Mac 未检测到可用版本，可先用 USB 连接完成首次配对。'
      : waitingDeviceHub
        ? '正在等待无线配对完成。请在 Device Hub 中点「+」选择「配对附近的设备」，并在手机打开「设置 → 隐私与安全性 → 开发者模式」输入配对码。'
        : '仅支持 iOS 27 及以上，需连接同一未隔离的 Wi-Fi（无需同一 Apple 账号）。',
    action: '',
  } : guideOf(
    device && (checking || needsSetup) ? { ...device, state: 'needs_setup', setup: checking ? 'checking' : nativeStep } : device,
    iosWireless || device?.connection === 'wifi',
  );
  const guide = pick && !device
    ? { ...baseGuide, now: 0, hint: '等待所选设备重新连接。请检查数据线或局域网，也可从左上角切换设备。', action: '' }
    : exclude && !device && (platform === 'ios' || (platform === 'android' && androidMode === 'usb') || (platform === 'harmony' && harmonyMode === 'usb'))
      ? {
          ...baseGuide,
          hint: platform === 'harmony'
            ? '在手机的开发者选项中打开「USB 调试」，用数据线连接电脑，或改用无线调试。支持 HarmonyOS 5 / 6 / 7 及旧版 2 / 3 / 4。'
            : platform === 'android'
              ? '在手机的开发者选项中打开「USB 调试」，用数据线连接电脑，或改用无线调试。'
              : baseGuide.hint,
        }
      : baseGuide;
  const guideActions: Record<string, [string, string]> = {
    mountDiskImage: ['下载并挂载', '正在准备'],
    pairDevice: ['连接设备', '正在连接'],
    startHelper: ['重试启动', '正在启动'],
    retryCheck: ['重新检测', '正在检测'],
    installHelper: helperNeedsUpdate ? ['更新', '正在更新'] : ['安装', '正在安装'],
    retryHarmonyAuth: [device?.setup === 'harmony_usb_denied' ? '重试授权' : '重新发起授权', '正在发起授权'],
  };
  const canSkipHelper = devicePlatform === 'ios' && !workbenchReady && guide.action === 'installHelper';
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
        } else if (['developer_mode', 'no_disk_image', 'install_helper', 'update_helper', 'update_helper_required', 'start_helper', 'ready'].includes(String(step))) {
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
  const [pageVisible, setPageVisible] = React.useState(
    () => typeof document === 'undefined' || document.visibilityState !== 'hidden',
  );
  const [pausedReason, setPausedReason] = React.useState<'' | 'hidden' | 'idle'>('');
  const paused = pausedReason !== '';
  React.useEffect(() => {
    if (typeof document === 'undefined') return;
    const sync = () => setPageVisible(document.visibilityState !== 'hidden');
    document.addEventListener('visibilitychange', sync);
    return () => document.removeEventListener('visibilitychange', sync);
  }, []);
  React.useEffect(() => {
    if (view !== 'live' || !active || !expanded || !deviceId || (!pageVisible && pausedReason === 'hidden')) return;
    let closed = false;
    let timer = 0;
    const refresh = async () => {
      try {
        const task = await api.deviceConsole('clientTask', { device: deviceId }) as AgentTask | null;
        if (!closed) setClientTask((prev) => (sameAgentTask(prev, task) ? prev : task));
      } finally {
        if (!closed) timer = window.setTimeout(() => void refresh().catch(() => {}), 1000);
      }
    };
    void refresh().catch(() => {});
    return () => { closed = true; window.clearTimeout(timer); setClientTask(null); };
  }, [active, api, deviceId, expanded, pageVisible, pausedReason, platform, view]);
  deviceRef.current = deviceId;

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

  // 设备工具推送准备进度与独立悬浮窗状态。
  React.useEffect(
    () =>
      api.onDeviceConsole?.((event) => {
        if (event.kind === 'setup') setSetupLine(String(event.line || ''));
        if (event.kind === 'floatState') {
          setFloatedDevice(event.open ? String(event.device || '') : '');
        }
        if (event.kind === 'floatAction' && String(event.device || '') === deviceRef.current) {
          const action = event.action as Record<string, unknown> | undefined;
          const receipt = event.receipt as ActionReceipt | undefined;
          if (action) {
            const label = describeUsbAction(action, receipt);
            if (receipt && !receipt.ok) log(`${label}失败：${receipt.error || '操作失败'}`, true);
            else log(label);
          }
        }
        if (event.kind === 'floatShot' && String(event.device || '') === deviceRef.current) {
          log('截图已保存');
        }
      }),
    [api, log],
  );

  // 进入工作台时同步独立悬浮窗状态，避免重入后与悬浮窗争抢同一画面流。
  React.useEffect(() => {
    if (!expanded || !active || !isDesktop()) return;
    let disposed = false;
    void Promise.resolve(api.deviceConsole('floatState'))
      .then((res) => {
        const state = res as { open?: boolean; device?: string } | null;
        if (!disposed) setFloatedDevice(state?.open && state.device ? state.device : '');
      })
      .catch(() => {});
    return () => { disposed = true; };
  }, [api, expanded, active]);

  // 监测舞台视口尺寸，自适应计算手机「适应窗口」基准大小。
  React.useEffect(() => {
    if (!expanded || view !== 'live') return;
    const el = stageViewportRef.current;
    if (!el) return;
    const measure = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setStageViewport((prev) =>
          Math.abs(prev.width - rect.width) > 1 || Math.abs(prev.height - rect.height) > 1
            ? { width: rect.width, height: rect.height }
            : prev,
        );
      }
    };
    measure();
    if (typeof ResizeObserver === 'undefined') {
      window.addEventListener('resize', measure);
      return () => window.removeEventListener('resize', measure);
    }
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [expanded, view, logCollapsed]);

  // Ctrl/Cmd + 0 快速恢复画面默认大小。
  React.useEffect(() => {
    if (!active || !expanded || view !== 'live') return;
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key === '0') {
        event.preventDefault();
        setStageScale(1);
        saveStageScale(1);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [active, expanded, view]);

  // 读取 Android / 鸿蒙真机物理圆角参数（分辨率变化时自动刷新，兼容折叠屏展开与折叠）。
  React.useEffect(() => {
    if (!active || !expanded || view !== 'live' || (devicePlatform !== 'android' && devicePlatform !== 'harmony') || !deviceId) {
      setDisplayMetrics(null);
      return;
    }
    let disposed = false;
    void Promise.resolve(api.deviceConsole('displayMetrics', { device: deviceId, platform: devicePlatform }))
      .then((res) => {
        if (!disposed) setDisplayMetrics((res as DeviceDisplayMetrics | null) ?? null);
      })
      .catch(() => {});
    return () => { disposed = true; };
  }, [api, active, expanded, view, devicePlatform, deviceId, frameSize.width, frameSize.height]);

  const start = React.useCallback(
    async (op: 'start' | 'restart' = 'start', target: Platform = 'ios') => {
      const request = ++serviceRequest.current;
      setStarting(true);
      setServiceError('');
      try {
        const result = (await api.deviceConsole(op,{ platform:target })) as {
          relay: string;
          relays?: Partial<Record<Platform, string>>;
          devices: Device[];
          mcp?: { command: string };
          deviceHubAvailable?: boolean;
        };
        if (request !== serviceRequest.current) return;
        setRelays((prev) => {
          const next: Partial<Record<Platform, string>> = { ...prev };
          if (result.relays) {
            for (const [key, value] of Object.entries(result.relays)) {
              if (typeof value === 'string' && value) next[key as Platform] = value;
            }
          }
          if (result.relay) next[target] = result.relay;
          return next;
        });
        setDevices(result.devices || []);
        setMcp(result.mcp || null);
        if (target === 'ios' && typeof result.deviceHubAvailable === 'boolean') setDeviceHubAvailable(result.deviceHubAvailable);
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

  // 旧版 HarmonyOS 2 / 3 / 4 通过 ADB 接入：如果在鸿蒙引导页中发现此类设备上线但尚未拿到 Android 画面中转，自动补齐。
  React.useEffect(() => {
    if (expanded && active && view !== 'choose' && device?.state === 'online' && !relays[devicePlatform] && !starting && !serviceError) {
      void start('start', devicePlatform);
    }
  }, [expanded, active, view, device?.state, devicePlatform, relays, starting, serviceError, start]);

  // USB 设备列表定时刷新；窗口隐藏时暂停后台轮询，回到前台立即刷新一次。
  const refreshDevices = React.useCallback(async () => {
    const request = serviceRequest.current;
    const revision = ++deviceListRevision.current;
    const list = (await api.deviceConsole(iosWireless ? 'usbDevices' : 'devices', { platform })) as Device[];
    if (request === serviceRequest.current && revision === deviceListRevision.current && Array.isArray(list)) {
      setDevices((prev) => {
        const next = iosWireless ? [...list, ...prev.filter((d) => d.platform !== 'ios')] : list;
        return sameDeviceList(prev, next) ? prev : next;
      });
    }
  }, [api, platform, iosWireless]);
  const checkDeviceHub = React.useCallback(async () => {
    try {
      const available = await api.deviceConsole('deviceHubAvailable');
      if (typeof available === 'boolean') setDeviceHubAvailable(available);
    } catch {
      /* 忽略环境探测失败 */
    }
  }, [api]);
  React.useEffect(() => {
    if (windowsHost || !expanded || !active || platform !== 'ios') return;
    let stale = false;
    void api.deviceConsole('deviceHubAvailable').then(available => {
      if (!stale && typeof available === 'boolean') setDeviceHubAvailable(available);
    }).catch(() => {});
    return () => { stale = true; };
  }, [api, windowsHost, expanded, active, platform]);
  React.useEffect(() => {
    if (!expanded || !active || (starting && !iosWireless) || !pageVisible) return;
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
  }, [refreshDevices, expanded, active, starting, iosWireless, pageVisible]);

  // 导航与会话分别管理：准备完成的设备直接进入工作台，返回设备列表时保留正在使用的设备和画面通道；画面中设备掉线时回到引导。
  React.useEffect(() => {
    if (!helperSkipped && !inPlaceHelperOp && skippedHelperId) setSkippedHelperId('');
    if (!device) return;
    if (view === 'live' && platform === 'android' && device.state === 'offline') {
      if (device.connection === 'wifi') {
        setAndroidMode('wifi');
        setWifiStep('connect');
        if (device.endpoint) setConnectAddr(device.endpoint);
      }
      setConnectedDevice(undefined);
      setView('guide');
      return;
    }
    if (view === 'guide' && workbenchReady) {
      setPick(device.id);
      if (ready) {
        setConnectedDevice(current => current?.id === device.id ? current : device);
        setSkippedHelperId('');
      }
      setView('live');
      return;
    }
    if (view === 'live' && ready) {
      setConnectedDevice(current => current?.id === device.id ? current : device);
    }
    if (view === 'live' && !workbenchReady && !helperSkipped && !inPlaceHelperOp && !starting) {
      setConnectedDevice(undefined);
      setView('guide');
    }
  }, [view, workbenchReady, ready, device, platform, starting, helperSkipped, inPlaceHelperOp, skippedHelperId]);

  // 画面连接彻底失败后检查 iOS 准备状态：若 XwX Phone 被删除或配对已失效，自动切回对应引导步骤。
  React.useEffect(() => {
    if (view !== 'live' || !active || !expanded || platform !== 'ios' || helperSkipped || link !== 'failed' || !deviceId) return;
    let stale = false;
    void api.deviceConsole('iosSetup', { device: deviceId }).then((step) => {
      if (stale || typeof step !== 'string') return;
      if (['no_disk_image', 'install_helper', 'update_helper', 'update_helper_required', 'usb_trust', 'trust', 'trust_record', 'developer_mode', 'passcode'].includes(step)) {
        setConnectedDevice(undefined);
        setProbe({ id: deviceId, step });
        setSetupError('');
        setView('guide');
      }
    }).catch(() => {});
    return () => { stale = true; };
  }, [active, api, deviceId, expanded, helperSkipped, link, platform, view]);

  const sessionDevice = expanded ? connectedDevice : undefined;
  const sessionDeviceId = sessionDevice?.id || '';
  // 日志与助手占用跟随设备会话。
  React.useEffect(() => {
    if (!sessionDevice) return;
    const d = sessionDevice;
    setRows([row('设备已连接', false, 'system')]);
    let session: string | undefined;
    const connectRun = actionQueue.current.then(async () => {
      const result = await api.deviceConsole('connect', { device: d.id, name: d.name, model: d.model, os: d.os, platform: d.platform }) as { session?: string } | null;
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
  }, [api, sessionDevice, log]);

  // 画面：经 Deck 本机中转连接设备服务的网页镜像，使用 WebCodecs 解码。
  // 窗口隐藏 30 秒自动暂停并在回到窗口时无感续连；前台 15 分钟无操作自动休眠。录制、回放、悬浮窗与 AI 操作期间不中断。
  const streamDeviceId = sessionDeviceId || deviceId;
  const isFloated = !!streamDeviceId && floatedDevice === streamDeviceId;
  const keepAlive = recording || replaying || !!agent || !!installing || isFloated;
  const [activityTick, bumpActivity] = React.useReducer((value: number) => value + 1, 0);
  const lastActivityRef = React.useRef(0);
  const markActivity = React.useCallback(() => {
    const now = Date.now();
    if (now - lastActivityRef.current < 2000) return;
    lastActivityRef.current = now;
    bumpActivity();
  }, []);
  const [streamEpoch, reconnectStream] = React.useReducer((value: number) => value + 1, 0);
  const resumeStream = React.useCallback(() => {
    setPausedReason('');
    lastActivityRef.current = Date.now();
    bumpActivity();
    reconnectStream();
  }, []);
  React.useEffect(() => {
    if (view !== 'live' || !active || !expanded || !deviceId) {
      setPausedReason('');
      return;
    }
    if (pageVisible) {
      setPausedReason((prev) => (prev === 'hidden' ? '' : prev));
      return;
    }
    if (keepAlive || pausedReason) return;
    const timer = window.setTimeout(() => {
      setPausedReason('hidden');
      log('窗口已隐藏，暂停设备连接', false, 'system');
    }, deviceTimeouts().hiddenMs);
    return () => window.clearTimeout(timer);
  }, [view, active, expanded, deviceId, pageVisible, keepAlive, pausedReason, log]);
  React.useEffect(() => {
    if (view !== 'live' || !active || !expanded || !deviceId || !pageVisible || keepAlive || pausedReason) return;
    const timer = window.setTimeout(() => {
      setPausedReason('idle');
      log('长时间未操作，已暂停设备连接', false, 'system');
    }, deviceTimeouts().idleMs);
    return () => window.clearTimeout(timer);
  }, [view, active, expanded, deviceId, pageVisible, keepAlive, pausedReason, activityTick, log]);
  // 与进入画面使用同一个就绪条件；返回设备列表时继续保持已连接会话的画面通道，弹出独立悬浮窗时由悬浮窗独占画面流。
  const streaming = active && expanded && !!relay && !paused && !isFloated && (
    view === 'live'
      ? ready && !!streamDeviceId
      : !!sessionDevice && (sessionDevice.platform === 'ios' || device?.state === 'online')
  );
  const [stalled, setStalled] = React.useState(false);
  React.useEffect(() => {
    setHasFrame(false);
    setFrameSize({ width: 0, height: 0 });
  }, [deviceId, view]);
  React.useEffect(() => {
    setStalled(false);
    if (!active || !expanded || view !== 'live' || helperSkipped || helperBlockedInWorkbench || paused || isFloated || link === 'live') return;
    const timer = window.setTimeout(() => {
      setStalled(true);
      log('未收到手机画面，请确认手机已解锁并保持网络畅通', true, 'system');
    }, deviceTimeouts().stallMs);
    return () => window.clearTimeout(timer);
  }, [active, expanded, view, helperSkipped, helperBlockedInWorkbench, paused, isFloated, link, deviceId, streamEpoch, log]);
  const winLegacyIos =
    devicePlatform === 'ios' &&
    windowsHost &&
    (isWindowsLegacyIos(device) ||
      ['install_helper', 'update_helper', 'update_helper_required', 'start_helper'].includes(
        nativeStep || device?.setup || '',
      ));
  const winCoreDirect = devicePlatform === 'ios' && windowsHost && !winLegacyIos;
  const winVideo = winCoreDirect && iosVideoOnWindows(device);
  // ---------- 手动输入 ----------
  React.useEffect(() => {
    if (!streaming || !streamDeviceId) return;
    return startDeviceVideoStream({
      canvas: () => canvasRef.current,
      relay,
      deviceId: streamDeviceId,
      preferVideo: winVideo,
      maxRetries: 3,
      onConnecting: (resume) => {
        setControl(false);
        setLink('connecting');
        if (!resume) setLinkNote('');
      },
      onLive: () => {
        setHasFrame(true);
        setControl(true);
        setLink('live');
        setLinkNote('');
      },
      onFrameSize: (width, height) => {
        setFrameSize({ width, height });
      },
      onServerReason: (reason, raw) => {
        // 设备工具已说明画面中断的原因。等待用户选择恢复方式，不再反复重启手机上的服务。
        setLinkNote(reason || raw);
        setLink('failed');
        log(reason ? `画面中断：${reason}` : '画面中断', true);
      },
      onDecodeError: (error) => {
        setLink('failed');
        setControl(false);
        setLinkNote(message(error));
      },
      onDisconnected: () => {
        setControl(false);
        setLink('failed');
      },
      onCleanup: () => {
        setControl(false);
      },
    });
  }, [streaming, relay, streamDeviceId, device?.connection, streamEpoch, log, platform, winVideo]);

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
        const actionOp = devicePlatform === 'harmony' ? 'harmonyAction' : devicePlatform === 'android' ? 'androidAction' : 'iosAction';
        receipt = await api.deviceConsole(actionOp, { ...action, source, step, totalSteps: step ? total : undefined, device: target }) as ActionReceipt;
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
  // 交还期间由用户操作手机，画面保持可控；弹出独立悬浮窗时由悬浮窗独占交互。
  const blocked = !control || paused || isFloated || (!!agent && agent.ask?.kind !== 'handoff') || replaying || helperSkipped || helperBlockedInWorkbench;
  React.useEffect(() => {
    if ((blocked || !!agent) && panel === 'input') setPanel('');
  }, [blocked, agent, panel]);
  const coreGestures = devicePlatform === 'ios' && windowsHost;
  const finger = React.useRef<{ id: number; from: Point; last: Point; t: number; moved: boolean; holdMs: number; zoom: boolean } | null>(null);
  const secondFinger = React.useRef<{ id: number; last: Point; distance: number; center: Point } | null>(null);
  React.useEffect(() => {
    finger.current = null;
    secondFinger.current = null;
    window.clearTimeout(holdTimerRef.current);
    setActiveTouch(null);
  }, [deviceId, blocked, view]);
  const at = pointerToDevicePoint;
  const fail = (e: unknown) => { log(message(e), true); showToast(message(e), 'error'); };
  const fingerDistance = deviceFingerDistance;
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
      await usbAction({ op: 'input', text: value });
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

  const install = async (op: string, extra?: Record<string, unknown>) => {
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
      } else if (op === 'retryHarmonyAuth') {
        const res = (await api.deviceConsole('retryHarmonyAuth', { device: deviceId })) as { devices?: Device[] } | null;
        if (deviceRef.current === deviceId && Array.isArray(res?.devices)) {
          setDevices(res.devices);
        }
        return;
      } else {
        await api.deviceConsole(
          op,
          op === 'installHelper'
            ? { device: deviceId, ...(device?.name ? { name: device.name } : {}), ...extra }
            : { device: deviceId, ...extra },
        );
      }
      if (deviceRef.current === deviceId) {
        refreshProbe();
        if (op === 'startHelper' || op === 'installHelper') {
          setProbe({ id: deviceId, step: 'ready' });
          setSkippedHelperId('');
          setDismissedUpdateId('');
        }
      }
    } catch (e) {
      if (deviceRef.current === deviceId) {
        const err = message(e);
        setSetupError(err);
        if (view === 'live') log(err, true, 'system');
      }
    } finally {
      setInstalling('');
    }
  };
  // 已配对设备进入工作台后自动尝试启动助手一次；若手机拒绝启动，留在工作台内提示重试。
  const attemptedStart = React.useRef('');
  React.useEffect(() => {
    if (!shouldProbe || view !== 'live' || nativeStep !== 'start_helper') {
      attemptedStart.current = '';
      return;
    }
    if (!setupError && !installing && attemptedStart.current !== deviceId) {
      attemptedStart.current = deviceId;
      void install('startHelper');
    }
  }, [deviceId, nativeStep, installing, setupError, view, shouldProbe]);
  // 与 XwX Deck「自动更新」开关同步：开启时发现新版助手自动在工作台原位更新一次；失败不循环重试。
  const attemptedAutoUpdate = React.useRef('');
  const [wasAutoUpdating, setWasAutoUpdating] = React.useState(false);
  React.useEffect(() => {
    if (!shouldProbe || view !== 'live' || !helperNeedsUpdate || !automaticUpdates) {
      attemptedAutoUpdate.current = '';
      setWasAutoUpdating(false);
      return;
    }
    if (!setupError && !installing && attemptedAutoUpdate.current !== deviceId && autoUpdateSettledId !== deviceId) {
      attemptedAutoUpdate.current = deviceId;
      setWasAutoUpdating(true);
      void install('installHelper', { auto: true }).then(() => {
        if (deviceRef.current === deviceId) {
          setAutoUpdateSettledId(deviceId);
          setWasAutoUpdating(false);
        }
      });
    }
  }, [deviceId, helperNeedsUpdate, automaticUpdates, installing, setupError, view, shouldProbe, autoUpdateSettledId]);
  React.useEffect(() => { setSetupError(''); setAutoUpdateSettledId(''); setWasAutoUpdating(false); }, [deviceId]);

  const recoveryNote = (setupError || (installing && (setupLine || (devicePlatform !== 'ios' && installing !== 'pairAndroid' && installing !== 'connectAndroid' && installing !== 'connectHarmony' && !installing.startsWith('qrAndroid'))))) && (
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
      setRelays((prev) => ({ ...prev, android: res.relay }));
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
      setRelays((prev) => ({ ...prev, android: res.relay }));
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

  const submitHarmonyConnect = async () => {
    const address = harmonyConnectAddr.trim();
    if (!address || installing) return;
    setInstalling('connectHarmony');
    setSetupError('');
    setSetupLine('');
    try {
      const res = (await api.deviceConsole('connectHarmony', { address })) as {
        id: string;
        devices: Device[];
        relay: string;
        relays?: Partial<Record<Platform, string>>;
        mcp?: { command: string };
      };
      setRelays((prev) => ({ ...prev, ...(res.relays || {}), harmony: res.relay }));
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

  const deviceRootRef = React.useRef<HTMLDivElement>(null);
  const viewTransitionRef = React.useRef<{
    direction: 'forward' | 'back';
    deviceId?: string;
    titleRect: RectSnapshot | null;
  } | null>(null);
  const prevDisplayedViewRef = React.useRef<string>('choose');
  const goBack = () => {
    setPanel('');
    setWaitingDeviceHub(false);
    if (view !== 'choose') {
      const heading = deviceRootRef.current?.querySelector<HTMLElement>('.tp-switch span, .tp-head-title');
      viewTransitionRef.current = { direction: 'back', deviceId: device?.id || pick || undefined, titleRect: captureRect(heading) };
      setExclude(null);
      setSetupError('');
      setView('choose');
      return;
    }
    setConnectedDevice(undefined);
    setExpanded(false);
  };
  const open = () => {
    setExpanded(true);
    setView('choose');
    setProbe(null);
    setSetupError('');
  };
  const ensureService = (p: Platform) => {
    if (!relays[p]) void start('start', p);
  };
  const choosePlatform = (p: Platform) => {
    viewTransitionRef.current = { direction: 'forward', titleRect: null };
    ensureService(p);
    setConnectedDevice(undefined);
    setWaitingDeviceHub(false);
    setPlatform(p);
    if (p === 'ios') setIosMode('usb');
    if (p === 'android') setAndroidMode('usb');
    if (p === 'harmony') setHarmonyMode('usb');
    setPick('');
    setExclude(null);
    setSetupError('');
    setView('guide');
  };
  const selectDevice = (d: Device) => {
    const safeId = typeof CSS !== 'undefined' && typeof CSS.escape === 'function' ? CSS.escape(d.id) : d.id;
    const rowTitle = deviceRootRef.current?.querySelector<HTMLElement>(`[data-device-id="${safeId}"] .tp-known-name`);
    viewTransitionRef.current = { direction: 'forward', deviceId: d.id, titleRect: captureRect(rowTitle) };
    const p: Platform = d.platform === 'harmony' ? 'harmony' : d.platform === 'android' ? 'android' : 'ios';
    ensureService(p);
    setPanel('');
    if (d.state === 'expired') {
      setPlatform(p);
      setPick('');
      setExclude(devices.filter((item) => item.platform === p && item.id !== d.id).map((item) => item.id));
      if (p === 'android') {
        setAndroidMode('wifi');
        setWifiStep('pair');
        setConnectAddr('');
      } else if (p === 'harmony') {
        setHarmonyMode('wifi');
        setHarmonyConnectAddr('');
      }
      setSetupError('');
      setView('guide');
      return;
    }
    setExclude(null);
    setWaitingDeviceHub(false);
    setPlatform(p);
    if (p === 'ios') setIosMode(d.connection === 'wifi' ? 'wifi' : 'usb');
    if (p === 'android') {
      if (d.endpoint) setConnectAddr(d.endpoint);
      if (d.state !== 'online' && d.connection === 'wifi') {
        setAndroidMode('wifi');
        setWifiStep('connect');
      } else {
        setAndroidMode('usb');
      }
    } else if (p === 'harmony') {
      if (d.endpoint) setHarmonyConnectAddr(d.endpoint);
      if (d.state !== 'online' && d.connection === 'wifi') {
        setHarmonyMode('wifi');
      } else {
        setHarmonyMode('usb');
      }
    }
    setPick(d.id);
    setSetupError('');
    if (d.id === connectedDevice?.id && d.state !== 'offline' && link !== 'failed') {
      setView('live');
    } else if (d.id !== deviceId || view === 'choose' || d.state !== 'online') {
      if (d.id !== connectedDevice?.id || d.state === 'offline' || link === 'failed') setConnectedDevice(undefined);
      setProbe(null);
      setView('guide');
    }
  };
  const pairNew = (p: Platform) => {
    ensureService(p);
    setConnectedDevice(undefined);
    setWaitingDeviceHub(false);
    setPanel('');
    setPlatform(p);
    if (p === 'ios') setIosMode('usb');
    if (p === 'android') {
      setAndroidMode('usb');
      setWifiStep('pair');
    } else if (p === 'harmony') {
      setHarmonyMode('usb');
    }
    setPick('');
    setExclude(
      devices
        .filter(
          (d) =>
            (p === 'harmony' ? d.platform === 'harmony' || d.osFamily === 'harmony' : d.platform === p) &&
            d.state === 'online',
        )
        .map((d) => d.id),
    );
    setSetupError('');
    setView('guide');
  };
  const restartPicture = async () => {
    if (!deviceId || installing) return;
    if (devicePlatform !== 'ios' || winCoreDirect) {
      setStalled(false);
      setLink('connecting');
      setLinkNote('');
      reconnectStream();
      return;
    }
    setInstalling('restartHelper');
    try {
      await api.deviceConsole('restartHelper', { device: deviceId });
      log('已重启 XwX Phone');
      setStalled(false);
      setLink('connecting');
      setLinkNote('');
      reconnectStream();
    } catch (e) {
      try {
        const step = await api.deviceConsole('iosSetup', { device: deviceId });
        if (typeof step === 'string' && ['install_helper', 'update_helper', 'update_helper_required', 'usb_trust', 'trust', 'trust_record', 'developer_mode', 'passcode'].includes(step)) {
          setConnectedDevice(undefined);
          setProbe({ id: deviceId, step });
          setSetupError('');
          setView('guide');
          return;
        }
      } catch {
        /* 无法读取设备状态时保留原始报错 */
      }
      log(message(e), true);
    } finally {
      setInstalling('');
    }
  };

  const disconnect = () => {
    setConnectedDevice(undefined);
    setPanel('');
    setView('choose');
  };
  const switchIosMode = (next: 'usb' | 'wifi') => {
    setSetupError('');
    setIosMode(next);
    if (next === 'wifi') {
      setPick('');
      setProbe(null);
      setExclude(candidates.filter(d => d.connection === 'wifi' && d.state !== 'offline').map(d => d.id));
      setWaitingDeviceHub(false);
      void checkDeviceHub();
    } else {
      setWaitingDeviceHub(false);
      setExclude(null);
    }
  };
  const openApplePairing = async () => {
    setSetupError('');
    setWaitingDeviceHub(true);
    try {
      await api.deviceConsole('openDeviceHub');
    } catch (error) {
      setWaitingDeviceHub(false);
      setSetupError(message(error));
    }
  };
  const [nowSec, setNowSec] = React.useState(() => Math.floor(Date.now() / 1000));
  const hasExpiringWireless = devices.some((d) => d.connection === 'wifi' && typeof d.wirelessExpiresAt === 'number' && d.wirelessExpiresAt > 0);
  React.useEffect(() => {
    if (!expanded || view !== 'choose' || !hasExpiringWireless) return;
    setNowSec(Math.floor(Date.now() / 1000));
    const timer = window.setInterval(() => setNowSec(Math.floor(Date.now() / 1000)), 60_000);
    return () => window.clearInterval(timer);
  }, [expanded, view, hasExpiringWireless]);

  // ---------- 渲染 ----------
  const displayedView = view === 'choose' || view === 'guide' || !device ? view : 'live';
  React.useLayoutEffect(() => {
    if (!expanded) {
      prevDisplayedViewRef.current = 'choose';
      viewTransitionRef.current = null;
      return;
    }
    const prev = prevDisplayedViewRef.current;
    prevDisplayedViewRef.current = displayedView;
    const root = deviceRootRef.current;
    if (!root || prev === displayedView) return;
    const pending = viewTransitionRef.current;
    viewTransitionRef.current = null;
    if (displayedView === 'choose') {
      if (pending?.deviceId) {
        const safeId = typeof CSS !== 'undefined' && typeof CSS.escape === 'function' ? CSS.escape(pending.deviceId) : pending.deviceId;
        const rowItem = root.querySelector<HTMLElement>(`[data-device-id="${safeId}"]`);
        const nameEl = rowItem?.querySelector<HTMLElement>('.tp-known-name');
        animateFlipRect(nameEl, pending.titleRect, { duration: 200, scale: 'uniform' });
        rowItem?.querySelector<HTMLButtonElement>('.tp-known-row')?.focus({ preventScroll: true });
      }
      animateSurfaceEnter(root.querySelector<HTMLElement>('.tp-choose'), { x: -8, duration: 160 });
    } else {
      const heading = root.querySelector<HTMLElement>('.tp-switch span, .tp-head-title');
      if (pending?.titleRect) animateFlipRect(heading, pending.titleRect, { duration: 220, scale: 'uniform' });
      const body = root.querySelector<HTMLElement>(displayedView === 'live' ? '.tp-device' : '.tp-guide');
      animateSurfaceEnter(body, { x: 10, delay: pending?.titleRect ? 45 : 0, duration: 180 });
    }
  }, [expanded, displayedView]);

  if (!expanded)
    return (
      <button type="button" className="tp-card" data-tool="device" onClick={open}>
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
  const missingAppleDriver = windowsHost && platform === 'ios' && /Apple 的驱动|Apple 设备|iTunes/.test(serviceError);
  const windowsLowIos = windowsHost && platform === 'ios' && !serviceError && (nativeStep === 'update' || device?.setup === 'update');
  const openAppleDriver = async (kind: 'apple-devices' | 'itunes') => {
    try {
      await api.deviceConsole('openAppleDriver', { kind });
    } catch (e) {
      showToast(message(e), 'error');
    }
  };
  const serviceErrorNote = serviceError && (
    <InlineErrorNotice
      className="tp-service"
      message={serviceError}
      source={`device-console:${platform}`}
      errorCode="device_service_error"
      actionLabel="重试"
      onAction={() => void start(relay ? 'restart' : 'start', platform)}
    />
  );

  // 左上角设备名：在引导页或画面页中可随时切换设备或配对新设备。
  const known = devices
    .filter((d) => d.platform === 'ios' || d.platform === 'android' || d.platform === 'harmony')
    .sort((a, b) => {
      const rank = (s: string) => (s === 'online' ? 0 : s === 'expired' ? 3 : s === 'offline' || s === 'disconnected' ? 2 : 1);
      return rank(a.state) - rank(b.state);
    });
  const hasDevices = known.length > 0;
  const title = view === 'choose'
    ? '真机调试'
    : exclude
      ? '配对新设备'
      : device
        ? displayNameOf(device)
        : platform === 'ios'
          ? '连接 Apple 设备'
          : platform === 'harmony'
            ? '连接鸿蒙设备'
            : '连接 Android 设备';
  const renameModal = (
    <RenameDeviceDialog
      open={renameTarget !== null}
      device={renameTarget}
      customName={renameTarget ? customNames[renameTarget.id] || '' : ''}
      onClose={() => setRenameTarget(null)}
      onSave={(nextName) => { if (renameTarget) updateDeviceName(renameTarget, nextName); }}
    />
  );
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
                      <b>{displayNameOf(d)}</b>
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
            <Menu.Item className="tp-switch-item" onClick={() => pairNew('harmony')}>
              <Plus />
              <span className="tp-switch-text"><b>连接新的鸿蒙设备</b></span>
            </Menu.Item>
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );

  if (view === 'choose' || view === 'guide' || !device) {
    const hasPairedFor = (p: Platform) =>
      known.some(
        (d) =>
          (p === 'harmony' ? d.platform === 'harmony' || d.osFamily === 'harmony' : d.platform === p) &&
          (d.state === 'online' || d.state === 'offline'),
      );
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
        <button
          type="button"
          className="tp-option"
          onClick={() => (hasPairedFor('harmony') ? pairNew('harmony') : choosePlatform('harmony'))}
        >
          <span className="tp-option-icon" aria-hidden="true">
            <HarmonyGlyph />
          </span>
          <b>鸿蒙</b>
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
              <Menu.Item
                className="conversation-header-menu-item tp-add-item"
                onClick={() => (hasPairedFor('harmony') ? pairNew('harmony') : choosePlatform('harmony'))}
              >
                <span className="tp-add-item-ic"><HarmonyGlyph /></span>
                <span>鸿蒙</span>
              </Menu.Item>
            </Menu.Popup>
          </Menu.Positioner>
        </Menu.Portal>
      </Menu.Root>
    );
    return (
      <div ref={deviceRootRef} className="tp-root" data-view={view}>
        <header className="tp-head">
          {back}
          {view === 'choose' ? <h1 className="tp-head-title">真机调试</h1> : switcher}
          {view === 'choose' && hasDevices && <div className="tp-head-actions">{connectMenu}</div>}
        </header>
        {view === 'choose' ? (
          <div className="tp-choose" data-has-devices={hasDevices ? 'true' : undefined}>
            {hasDevices ? (
              <section className="tp-known" aria-label="已发现的设备">
                <Tooltip.Provider delay={150}>
                  <div className="tp-known-list">
                    {known.map((d) => {
                      const shownName = displayNameOf(d);
                      const sub = deviceSubtitle(d, customNames[d.id]);
                      const status = deviceStatus(d);
                      const expiry = wirelessExpiryOf(d, nowSec);
                      const expired = expiry?.kind === 'expired';
                      const online = d.state === 'online' && !expired;
                      return (
                        <div
                          key={d.id}
                          className="tp-known-item"
                          data-device-id={d.id}
                          data-online={online ? 'true' : undefined}
                          data-expired={expired ? 'true' : undefined}
                        >
                          <button type="button" className="tp-known-row" onClick={() => selectDevice(d)}>
                            <span className="tp-known-icon" aria-hidden="true">
                              {d.platform === 'ios' ? <TabletSmartphone /> : <Smartphone />}
                            </span>
                            <span className="tp-known-main">
                              <b className="tp-known-name">{shownName}</b>
                              {(sub.os || sub.detail) && (
                                <span className="tp-known-meta">
                                  {sub.os && <span>{sub.os}</span>}
                                  {sub.detail && (
                                    <span className={sub.mono ? 'tp-known-endpoint' : undefined}>{sub.detail}</span>
                                  )}
                                </span>
                              )}
                            </span>
                          </button>
                          <div className="tp-known-end">
                            {expiry ? (
                              <HoverTip content={expiry.help} side="top" align="end" sideOffset={8} delay={150}>
                                <span
                                  className="tp-known-signal"
                                  data-expiry={expiry.kind}
                                  data-offline={!online && expiry.kind !== 'expired' ? 'true' : undefined}
                                  tabIndex={0}
                                  aria-label={expiry.kind === 'expired' ? '无线配对已过期' : expiry.kind === 'warning' ? '无线配对即将过期' : status}
                                >
                                  <WirelessSignalIcon expiry={expiry} />
                                </span>
                              </HoverTip>
                            ) : online ? (
                              <span className="tp-known-signal" title={status} aria-label={status}>
                                <SignalGlyph connection={d.connection} />
                              </span>
                            ) : null}
                            <Menu.Root>
                              <Menu.Trigger type="button" className="tp-known-more" aria-label={`${shownName} 的更多操作`}
                                disabled={removing === d.id}>
                                {removing === d.id ? <LoaderCircle className="tp-spin" /> : <Ellipsis />}
                              </Menu.Trigger>
                              <Menu.Portal>
                                <Menu.Positioner className="conversation-header-menu-positioner" align="end" sideOffset={4}>
                                  <Menu.Popup className="conversation-header-menu provider-menu">
                                    <Menu.Item className="conversation-header-menu-item tp-rename-item" onClick={() => setRenameTarget(d)}>
                                      重命名设备
                                    </Menu.Item>
                                    {d.id === sessionDeviceId && (
                                      <Menu.Item className="conversation-header-menu-item" data-danger="true" onClick={disconnect}>
                                        断开连接
                                      </Menu.Item>
                                    )}
                                    {canRemove(d) && (
                                      <Menu.Item className="conversation-header-menu-item tp-remove-item" data-danger="true" onClick={() => void removeDevice(d)}>
                                        移除设备
                                      </Menu.Item>
                                    )}
                                  </Menu.Popup>
                                </Menu.Positioner>
                              </Menu.Portal>
                            </Menu.Root>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </Tooltip.Provider>
              </section>
            ) : (
              <div className="tp-empty">
                {options}
              </div>
            )}
            {serviceErrorNote}
          </div>
        ) : (
          <section className="tp-guide" aria-label={platform === 'ios' ? '连接 Apple 设备' : platform === 'harmony' ? '连接鸿蒙设备' : '连接 Android 设备'}>
            {platform === 'ios' && !windowsHost && !serviceError && (!device || guide.now <= 1) && (
              <div className="tp-guide-mode">
                <SegmentedControl
                  label="Apple 设备连接方式"
                  value={iosMode}
                  disabled={!!installing}
                  options={[
                    { value: 'usb', label: 'USB 连接' },
                    { value: 'wifi', label: '无线配对' },
                  ]}
                  onValueChange={switchIosMode}
                />
              </div>
            )}
            {platform === 'harmony' && !serviceError && (
              <div className="tp-guide-mode">
                <SegmentedControl
                  label="鸿蒙连接方式"
                  value={harmonyMode}
                  disabled={!!installing}
                  options={[
                    { value: 'usb', label: 'USB 连接' },
                    { value: 'wifi', label: '无线调试' },
                  ]}
                  onValueChange={(next) => {
                    setSetupError('');
                    setHarmonyMode(next);
                    if (next === 'wifi' && device?.endpoint && !harmonyConnectAddr) {
                      setHarmonyConnectAddr(device.endpoint);
                    }
                  }}
                />
              </div>
            )}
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
                    (iosWireless && !device && waitingDeviceHub) ||
                    installing === 'mountDiskImage' ||
                    installing === 'mountLocalDiskImage' ||
                    installing === 'installHelper' ||
                    installing === 'startHelper' ||
                    installing === 'pairAndroid' ||
                    installing === 'connectAndroid' ||
                    installing === 'connectHarmony' ||
                    installing === 'retryHarmonyAuth' ||
                    installing === 'qrAndroidStart' ||
                    installing === 'qrAndroidWait' ||
                    (!installing &&
                      (guide.action === 'requestUsbTrust' ||
                        device?.setup === 'harmony_usb_trust' ||
                        ['preparing', 'disk_image'].includes(nativeStep) ||
                        (!windowsHost && nativeStep === 'no_disk_image'))));
                const hintText =
                  starting &&
                  !serviceError &&
                  !device &&
                  !iosWireless &&
                  (platform === 'ios' || (platform === 'android' && androidMode === 'usb') || (platform === 'harmony' && harmonyMode === 'usb'))
                    ? setupLine || '正在准备设备连接…'
                    : guide.hint;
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
                        {iosWireless && !device && !serviceError && (
                          <>
                            {deviceHubAvailable && !waitingDeviceHub && (
                              <ol className="tp-wireless-steps">
                                <li>点击下方「打开 Device Hub」，点「+」选择「配对附近的设备」。</li>
                                <li>在手机上打开「设置 → 隐私与安全性 → 开发者模式」并保持解锁亮屏。</li>
                                <li>在手机上输入电脑显示的配对码，完成后设备会自动出现在这里。</li>
                              </ol>
                            )}
                            <div className="tp-guide-actions">
                              {!deviceHubAvailable ? (
                                <>
                                  <Button type="button" variant="default" size="sm" onClick={() => switchIosMode('usb')}>
                                    改用 USB 连接
                                  </Button>
                                  <Button type="button" variant="outline" size="sm" onClick={() => void checkDeviceHub()}>
                                    重新检测
                                  </Button>
                                </>
                              ) : waitingDeviceHub ? (
                                <>
                                  <Button type="button" variant="outline" size="sm" onClick={() => void openApplePairing()}>
                                    重新打开 Device Hub
                                  </Button>
                                  <Button type="button" variant="ghost" size="sm" onClick={() => switchIosMode('usb')}>
                                    改用 USB 连接
                                  </Button>
                                </>
                              ) : (
                                <>
                                  <Button type="button" variant="default" size="sm" onClick={() => void openApplePairing()}>
                                    打开 Device Hub
                                  </Button>
                                  <Button type="button" variant="ghost" size="sm" onClick={() => switchIosMode('usb')}>
                                    改用 USB 连接
                                  </Button>
                                </>
                              )}
                            </div>
                          </>
                        )}
                        {platform === 'harmony' && harmonyMode === 'usb' && guide.now === 0 && (
                          <details className="tp-pair-help">
                            <summary>找不到开发者选项？</summary>
                            <p>新旧版本鸿蒙均支持。按系统版本打开「USB 调试」后插上数据线即可自动识别。</p>
                            <dl>
                              {HARMONY_DEV_PATHS.map(([ver, path]) => (
                                <React.Fragment key={ver}><dt>{ver}</dt><dd>{path}</dd></React.Fragment>
                              ))}
                            </dl>
                          </details>
                        )}
                        {platform === 'harmony' && harmonyMode === 'wifi' && !serviceError && (
                          <>
                            <details className="tp-pair-help">
                              <summary>找不到「无线调试」？</summary>
                              <p>手机和电脑需连接同一 Wi-Fi。在 HarmonyOS 5 / 6 / 7 的「设置 → 系统 → 开发者选项」中打开「无线调试」，即可看到 IP 地址和端口。</p>
                              <p className="tp-pair-help-foot">旧版 HarmonyOS 2 / 3 / 4 建议先使用「USB 连接」，或从 Android 入口进行无线配对。</p>
                            </details>
                            <div className="tp-wifi-fields">
                              <label className="tp-wifi-field tp-wifi-addr">
                                <span>连接地址</span>
                                <input
                                  type="text"
                                  className="txt-input tp-wifi-input"
                                  value={harmonyConnectAddr}
                                  placeholder="如 192.168.1.20:5555"
                                  aria-label="鸿蒙连接地址"
                                  disabled={!!installing}
                                  onChange={(e) => setHarmonyConnectAddr(e.target.value)}
                                  onKeyDown={(e) => {
                                    if (e.key === 'Enter') {
                                      e.preventDefault();
                                      void submitHarmonyConnect();
                                    }
                                  }}
                                />
                              </label>
                            </div>
                          </>
                        )}
                        {platform === 'android' && androidMode === 'usb' && guide.now === 0 && (
                          <details className="tp-pair-help">
                            <summary>找不到开发者选项？</summary>
                            <p>在设置中打开下列项目，连续轻点版本号 7 次，再搜索「USB 调试」。不同系统版本的菜单名称可能略有差异。</p>
                            <dl>
                              {ANDROID_DEV_PATHS.map(([brand, path]) => (
                                <React.Fragment key={brand}><dt>{brand}</dt><dd>{path}</dd></React.Fragment>
                              ))}
                            </dl>
                          </details>
                        )}
                        {platform === 'android' && androidMode === 'wifi' && !serviceError && (
                          <details className="tp-pair-help">
                            <summary>找不到「无线调试」？</summary>
                            {qrSupported ? (
                              <>
                                <p>手机和电脑需连接同一 Wi-Fi。在设置中打开下列项目，连续轻点版本号 7 次开启「开发者选项」，再搜索进入「无线调试」（Android 11 及以上支持）。</p>
                                <dl>
                                  {ANDROID_DEV_PATHS.map(([brand, path]) => (
                                    <React.Fragment key={brand}><dt>{brand}</dt><dd>{path}</dd></React.Fragment>
                                  ))}
                                </dl>
                                <p className="tp-pair-help-foot">打开「无线调试」开关后，点击文字进入详情页即可找到二维码配对、配对码和 IP 端口。</p>
                              </>
                            ) : (
                              <>
                                <p>Android 10 及更早版本没有系统「无线调试」页面，建议切换「USB 连接」。升级至 Android 11 及以上后，可按下表连续轻点版本号 7 次开启「开发者选项」，再搜索进入「无线调试」。</p>
                                <dl>
                                  {ANDROID_DEV_PATHS.map(([brand, path]) => (
                                    <React.Fragment key={brand}><dt>{brand}</dt><dd>{path}</dd></React.Fragment>
                                  ))}
                                </dl>
                              </>
                            )}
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
                            missingAppleDriver ? (
                              <>
                                <Button type="button" variant="default" size="sm" onClick={() => void openAppleDriver('apple-devices')}>
                                  <Download />
                                  下载「Apple 设备」
                                </Button>
                                <Button type="button" variant="outline" size="sm" onClick={() => void openAppleDriver('itunes')}>
                                  <Download />
                                  下载 iTunes
                                </Button>
                                <Button type="button" variant="ghost" size="sm" onClick={() => void start(relay ? 'restart' : 'start', platform)}>
                                  <RotateCw />
                                  重试
                                </Button>
                              </>
                            ) : (
                              <Button type="button" variant="default" size="sm" onClick={() => void start(relay ? 'restart' : 'start', platform)}>
                                <RotateCw />
                                重试
                              </Button>
                            )
                          )}
                          {!serviceError && platform === 'harmony' && harmonyMode === 'wifi' && (
                            <Button
                              type="button"
                              variant="default"
                              size="sm"
                              reserveLabel="正在连接"
                              disabled={!!installing || !harmonyConnectAddr.trim()}
                              focusableWhenDisabled={installing === 'connectHarmony'}
                              aria-busy={installing === 'connectHarmony' || undefined}
                              onClick={() => void submitHarmonyConnect()}
                            >
                              {installing === 'connectHarmony' ? '正在连接' : pick && device?.state === 'offline' ? '重新连接' : '连接设备'}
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
                                  reserveLabel="正在配对"
                                  disabled={!!installing || !pairAddr.trim() || !pairCode.trim()}
                                  focusableWhenDisabled={installing === 'pairAndroid'}
                                  aria-busy={installing === 'pairAndroid' || undefined}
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
                                reserveLabel="正在连接"
                                disabled={!!installing || !connectAddr.trim()}
                                focusableWhenDisabled={installing === 'connectAndroid'}
                                aria-busy={installing === 'connectAndroid' || undefined}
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
                                <Button type="button" variant="outline" size="sm" reserveLabel="正在挂载"
                                  disabled={!!installing}
                                  focusableWhenDisabled={installing === 'mountLocalDiskImage'}
                                  aria-busy={installing === 'mountLocalDiskImage' || undefined}
                                  onClick={() => void install('mountLocalDiskImage')}>
                                  {installing === 'mountLocalDiskImage' ? '正在挂载' : '选择本机文件夹'}
                                </Button>
                              )}
                              <Button
                                type="button"
                                variant={guide.action === 'retryHarmonyAuth' && device?.setup !== 'harmony_usb_denied' ? 'outline' : 'default'}
                                size="sm"
                                reserveLabel={guideActions[guide.action]?.[1]}
                                disabled={!!installing}
                                focusableWhenDisabled={installing === guide.action}
                                aria-busy={installing === guide.action || undefined}
                                onClick={() => void install(guide.action)}
                              >
                                {guideActions[guide.action]?.[installing === guide.action ? 1 : 0]}
                              </Button>
                              {windowsLowIos && (
                                <Button type="button" variant="ghost" size="sm" onClick={goBack}>
                                  返回设备列表
                                </Button>
                              )}
                            </>
                          )}
                          {!serviceError && requestingTrust && trustError && (
                            <Button type="button" variant="default" size="sm" onClick={retryTrust}>重试连接</Button>
                          )}
                          {!serviceError && canSkipHelper && !installing && (
                            <Button
                              type="button"
                              variant="ghost"
                              size="sm"
                              className="tp-skip-helper"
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
            {iosWireless && !device && !serviceError && deviceHubAvailable && (
              <details className="tp-pair-help tp-guide-foot">
                <summary>局域网搜不到设备或没弹出配对码？</summary>
                <ul>
                  <li>无线配对依赖局域网广播发现，路由器或企业 Wi-Fi 若存在设备隔离、跨网段或组播拦截，将无法发现设备。</li>
                  <li>建议切回「USB 连接」完成首次信任，Deck 会自动开启无线连接并记录设备地址，之后拔线即可无线使用。</li>
                  <li>继续使用无线配对时，请确认系统为 iOS 27 或 iPadOS 27 及以上，且手机停留在「设置 → 隐私与安全性 → 开发者模式」页面。</li>
                </ul>
              </details>
            )}
          </section>
        )}
        {renameModal}
      </div>
    );
  }

  const screenW = frameSize.width > 0 ? frameSize.width : 393;
  const screenH = frameSize.height > 0 ? frameSize.height : 852;
  const frameAspect = screenW / screenH;
  const frameGeometry = resolveDeviceFrame({
    platform: devicePlatform,
    model: device.model,
    productType: device.productType,
    name: device.name,
    brand: device.brand,
    screenWidth: screenW,
    screenHeight: screenH,
    displayMetrics,
  });
  const fitScreenSize = computeFitScreenSize(
    frameGeometry,
    frameAspect,
    stageViewport.width,
    stageViewport.height,
  );
  const scaledScreenW = Math.max(120, Math.round(fitScreenSize.width * stageScale));
  const scaledScreenH = Math.max(120, Math.round(fitScreenSize.height * stageScale));
  const effectiveLogCollapsed = logCollapsed && !agent?.ask;
  const toggleLogSidebar = () => {
    const next = !effectiveLogCollapsed;
    setLogCollapsed(next);
    saveLogCollapsed(next);
  };
  const openOrFocusFloat = async () => {
    if (floatBusy || !device || !relay) return;
    setFloatBusy(true);
    try {
      if (isFloated) {
        const res = (await api.deviceConsole('focusFloat')) as { open?: boolean } | null;
        if (!res?.open) {
          setFloatedDevice('');
        }
        return;
      }
      await api.deviceConsole('openFloat', {
        device,
        displayName: displayNameOf(device),
        relay,
        alwaysOnTop: true,
        aspect: frameAspect,
      });
      setFloatedDevice(device.id);
    } catch (e) {
      showToast(message(e), 'error');
      log(message(e), true, 'system');
    } finally {
      setFloatBusy(false);
    }
  };
  const closeFloatWindow = async () => {
    if (floatBusy) return;
    setFloatBusy(true);
    try {
      await api.deviceConsole('closeFloat');
      setFloatedDevice('');
    } catch (e) {
      showToast(message(e), 'error');
    } finally {
      setFloatBusy(false);
    }
  };
  const onStageWheel = (e: React.WheelEvent<HTMLDivElement>) => {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    const step = e.deltaY < 0 ? 0.08 : -0.08;
    setStageScale((prev) => {
      let next = Math.min(MAX_STAGE_SCALE, Math.max(MIN_STAGE_SCALE, prev + step));
      if (Math.abs(next - 1) < 0.03) next = 1;
      next = Math.round(next * 100) / 100;
      saveStageScale(next);
      return next;
    });
  };
  const helperOverlay =
    inPlaceHelperOp ||
    helperSkipped ||
    helperAutoUpdating ||
    helperUpdateRequired ||
    (devicePlatform === 'ios' && (nativeStep === 'start_helper' || (helperUpdateOptional && !!setupError)));
  const pictureFailed = !helperOverlay && !paused && !isFloated && (link === 'failed' || stalled);
  const helperOverlayFailed = !inPlaceHelperOp && !!setupError;
  const screenReason = cleanDeviceReason(linkNote);
  const screenRestarting = pictureFailed && installing === 'restartHelper';
  const screenBusy =
    !isFloated &&
    (inPlaceHelperOp ||
      helperAutoUpdating ||
      screenRestarting ||
      (devicePlatform === 'ios' && nativeStep === 'start_helper' && !setupError) ||
      (!helperOverlay && !paused && !!relay && !pictureFailed));
  const showUpdateBanner =
    helperUpdateOptional &&
    !helperAutoUpdating &&
    !inPlaceHelperOp &&
    !setupError &&
    dismissedUpdateId !== deviceId;
  return (
    <div
      ref={deviceRootRef}
      className="tp-root"
      data-view="live"
      onPointerDown={markActivity}
      onKeyDown={markActivity}
      onWheel={markActivity}
    >
      <header className="tp-head">
        {back}
        {switcher}
        <span className="tp-head-sub">
          <span>{device.connection === 'wifi' ? '无线' : 'USB'}</span>
          {formatDeviceOs(device) && <span>{formatDeviceOs(device)}</span>}
        </span>
        <div className="tp-head-actions">
          <Button ref={clientTriggerRef} type="button" variant="ghost" size="sm" aria-haspopup="dialog" aria-expanded={sheet} onClick={() => setSheet(true)} disabled={!mcp}>
            <Link />
            接入客户端
          </Button>
          {isDesktop() && (
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="tp-head-icon-btn"
              aria-label={isFloated ? '切到独立悬浮窗' : '独立悬浮窗'}
              title={isFloated ? '切到独立悬浮窗' : '在独立悬浮窗中打开'}
              aria-pressed={isFloated}
              disabled={floatBusy || !relay || helperOverlay}
              onClick={() => void openOrFocusFloat()}
            >
              <PictureInPicture2 />
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="tp-head-icon-btn"
            aria-label={effectiveLogCollapsed ? '展开操作日志' : '收起操作日志'}
            title={effectiveLogCollapsed ? '展开操作日志' : '收起操作日志'}
            aria-pressed={!effectiveLogCollapsed}
            onClick={toggleLogSidebar}
          >
            {effectiveLogCollapsed ? <PanelRightOpen /> : <PanelRightClose />}
          </Button>
        </div>
      </header>
      {serviceErrorNote}
      {!helperOverlay && recoveryNote}
      <div className="tp-device" data-mode="live" data-log-collapsed={effectiveLogCollapsed ? 'true' : undefined}>
        <div className="tp-stage">
          {showUpdateBanner && (
            <div className="tp-update-banner" role="status">
              <Download aria-hidden="true" />
              <span>发现新版 XwX Phone</span>
              <button
                type="button"
                className="tp-mini"
                data-primary="true"
                disabled={!!installing}
                onClick={() => void install('installHelper')}
              >
                立即更新
              </button>
              <button
                type="button"
                className="tp-update-close"
                aria-label="稍后更新"
                title="稍后更新"
                onClick={() => setDismissedUpdateId(deviceId)}
              >
                <X />
              </button>
            </div>
          )}
          {agent && (
            <div className="tp-agent" role="status">
              <Bot />
              <span>
                {agent.agent} 正在操作{agent.title ? `：${agent.title}` : ''}
              </span>
              <Button variant="danger-ghost" size="sm" type="button" onClick={() => void stopAgent()}>
                停止 AI
              </Button>
            </div>
          )}
          <div className="tp-stage-viewport" ref={stageViewportRef} onWheel={onStageWheel}>
            <div className="tp-phone-anchor">
              <DevicePhoneFrame
                geometry={frameGeometry}
                screenWidth={scaledScreenW}
                screenHeight={scaledScreenH}
                fitWidth={fitScreenSize.width}
                fitHeight={fitScreenSize.height}
                scale={stageScale}
                resizable
                viewportRef={stageViewportRef}
                onScaleChange={(next) => setStageScale(next)}
                onScaleCommit={(next) => saveStageScale(next)}
                onResetScale={() => {
                  setStageScale(1);
                  saveStageScale(1);
                }}
              >
                <div className="tp-screen" data-blocked={blocked ? 'true' : undefined}>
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
                  {(helperOverlay || paused || isFloated || link !== 'live') && (
                    <div
                      className="tp-screen-note"
                      data-failed={pictureFailed || helperOverlayFailed ? 'true' : undefined}
                      data-has-frame={hasFrame && !isFloated ? 'true' : undefined}
                    >
                      {isFloated ? (
                        <PictureInPicture2 className="tp-screen-icon" aria-hidden="true" />
                      ) : screenBusy ? (
                        <LoaderCircle className="tp-spin tp-screen-icon" aria-hidden="true" />
                      ) : pictureFailed ? (
                        <WifiOff className="tp-screen-icon" aria-hidden="true" />
                      ) : paused && !helperOverlay ? (
                        <Pause className="tp-screen-icon" aria-hidden="true" />
                      ) : null}
                      <span className="tp-screen-title">
                        {isFloated
                          ? '已在独立悬浮窗中显示'
                          : inPlaceHelperOp
                            ? installing === 'startHelper'
                              ? '正在启动 XwX Phone'
                              : helperNeedsUpdate
                                ? wasAutoUpdating ? '正在自动更新 XwX Phone' : '正在更新 XwX Phone'
                                : '正在安装 XwX Phone'
                          : helperAutoUpdating
                            ? '正在自动更新 XwX Phone'
                          : devicePlatform === 'ios' && nativeStep === 'start_helper'
                            ? setupError ? '未能启动 XwX Phone' : '正在启动 XwX Phone'
                          : helperNeedsUpdate && setupError
                            ? '更新 XwX Phone 失败'
                          : helperUpdateRequired
                            ? '需要更新 XwX Phone'
                          : helperSkipped
                            ? setupError ? '安装 XwX Phone 失败' : '安装 XwX Phone 后即可控制设备'
                          : paused
                            ? pausedReason === 'idle'
                              ? '长时间未操作，已暂停连接'
                              : '窗口已隐藏，已暂停连接'
                          : !relay ? '镜像未连接'
                          : screenRestarting ? '正在重新连接'
                          : pictureFailed ? (stalled && !screenReason ? '未收到手机画面' : '画面已中断')
                          : screenReason || '正在读取画面'}
                      </span>
                      {isFloated && (
                        <div className="tp-screen-actions">
                          <button type="button" className="tp-primary" disabled={floatBusy} onClick={() => void openOrFocusFloat()}>
                            切到悬浮窗
                          </button>
                          <button type="button" className="tp-screen-link" disabled={floatBusy} onClick={() => void closeFloatWindow()}>
                            收回到主窗口
                          </button>
                        </div>
                      )}
                      {!isFloated && helperSkipped && !inPlaceHelperOp && (
                        <div className="tp-screen-actions">
                          <button type="button" className="tp-primary" onClick={() => void install('installHelper')}>
                            {setupError ? '重试安装' : '继续安装'}
                          </button>
                        </div>
                      )}
                      {!isFloated && helperUpdateRequired && !helperAutoUpdating && !setupError && !inPlaceHelperOp && (
                        <div className="tp-screen-actions">
                          <button type="button" className="tp-primary" disabled={!!installing} onClick={() => void install('installHelper')}>
                            立即更新
                          </button>
                        </div>
                      )}
                      {!isFloated && devicePlatform === 'ios' && nativeStep === 'start_helper' && !!setupError && !inPlaceHelperOp && (
                        <div className="tp-screen-actions">
                          <button type="button" className="tp-primary" disabled={!!installing} onClick={() => void install('startHelper')}>
                            重试启动
                          </button>
                        </div>
                      )}
                      {!isFloated && helperNeedsUpdate && !!setupError && !inPlaceHelperOp && (
                        <div className="tp-screen-actions">
                          <button type="button" className="tp-primary" disabled={!!installing} onClick={() => void install('installHelper')}>
                            重试更新
                          </button>
                          {!helperUpdateRequired && (
                            <button
                              type="button"
                              className="tp-screen-link"
                              disabled={!!installing}
                              onClick={() => {
                                setAutoUpdateSettledId(deviceId);
                                setSetupError('');
                              }}
                            >
                              继续使用当前版本
                            </button>
                          )}
                        </div>
                      )}
                      {!isFloated && paused && !helperOverlay && (
                        <div className="tp-screen-actions">
                          <button type="button" className="tp-primary" onClick={resumeStream}>
                            重新连接
                          </button>
                        </div>
                      )}
                      {!isFloated && pictureFailed && (
                        <div className="tp-screen-actions">
                          <button type="button" className="tp-primary" disabled={!!installing} onClick={() => void restartPicture()}>
                            {screenRestarting ? '正在重连' : '重新连接'}
                          </button>
                        </div>
                      )}
                    </div>
                  )}
                </div>
              </DevicePhoneFrame>
            </div>
          </div>
          <div className="tp-stage-footer">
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
                disabled={!!agent || helperOverlay || replaying}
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
                disabled={replaying || helperOverlay}
                onClick={() => void toggleRecording()}
              >
                {recording ? <Square /> : <Circle />}
              </button>
              <button type="button" title="截图" aria-label="截图" disabled={link !== 'live' || paused} onClick={() => void shot()}>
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
              </div>
            )}
            {panel === 'more' && (
              <div className="tp-pop tp-pop-menu" role="menu" aria-label="更多操作">
                <div className="tp-menu">
                  {helperNeedsUpdate && (
                    <button
                      type="button"
                      role="menuitem"
                      disabled={!!installing}
                      onClick={() => {
                        setPanel('');
                        void install('installHelper');
                      }}
                    >
                      <Download />
                      更新 XwX Phone
                    </button>
                  )}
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
                    onClick={disconnect}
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
                  <Button variant="danger-ghost" size="sm" type="button" className="tp-take-stop" onClick={() => void toggleRecording()}>
                    <Square aria-hidden="true" />
                    完成录制
                  </Button>
                </>
              ) : replaying ? (
                <>
                  <LoaderCircle className="tp-spin" />
                  <span className="tp-take-text">正在回放<em>{playing?.name}</em><em>{replayStep}/{steps} 步</em></span>
                  <Button variant="danger-ghost" size="sm" type="button" className="tp-take-stop" onClick={() => { stopReplay(); log('已停止回放'); }}>
                    <Square aria-hidden="true" />
                    停止
                  </Button>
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
        </div>
        {!effectiveLogCollapsed && (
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
              <ul ref={takesScrollFadeRef}>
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
                      data-danger="true"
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
                  data-danger="true"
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
            <ol ref={logScrollFadeRef}>
              {rows.map((r) => (
                <li key={r.id} role={r.failed ? 'alert' : undefined} data-failed={r.failed ? 'true' : undefined} data-kind={r.kind || 'action'}>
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
        )}
      </div>
      <ClientLinks
        open={sheet && !!mcp}
        platform={devicePlatform}
        device={deviceId}
        deviceName={displayNameOf(device) || '当前设备'}
        finalFocus={clientTriggerRef}
        onClose={() => setSheet(false)}
        onLinked={(label, linked) => log(linked ? `已接入 ${label}` : `已从 ${label} 移除`, false, 'system')}
      />
      {renameModal}
    </div>
  );
}

/** 「自定义设备名称」：按设备 ID 仅保存于本机显示，不修改手机系统设置。 */
function RenameDeviceDialog(props: {
  open: boolean;
  device: Device | null;
  customName: string;
  onClose: () => void;
  onSave: (name: string) => void;
}) {
  const { open, device, customName, onClose, onSave } = props;
  const lastDeviceRef = React.useRef<Device | null>(device);
  if (device) lastDeviceRef.current = device;
  const shownDevice = device ?? lastDeviceRef.current;
  const original = shownDevice ? shownDevice.name || shownDevice.model : '';
  const [draft, setDraft] = React.useState(customName || original);
  const inputRef = React.useRef<HTMLInputElement>(null);
  React.useEffect(() => {
    if (!open || !device) return;
    const orig = device.name || device.model;
    setDraft(customName || orig);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (el) {
        el.focus();
        el.select();
      }
    });
  }, [open, device, customName]);
  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    onSave(draft);
  };
  return (
    <Dialog.Root open={open} onOpenChange={(next) => { if (!next) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Backdrop className="tp-sheet-layer" />
        <Dialog.Popup className="tp-sheet tp-rename-sheet" aria-label="自定义设备名称" initialFocus={inputRef}>
          <div className="tp-sheet-head">
            <Dialog.Title>自定义设备名称</Dialog.Title>
            <Button type="button" variant="ghost" size="icon" className="tp-sheet-close" aria-label="关闭" onClick={onClose}>
              <X size={18} strokeWidth={1.6} aria-hidden="true" />
            </Button>
          </div>
          <p>仅在当前电脑显示，不会修改手机本身的名称。</p>
          <form className="tp-rename-form" onSubmit={submit}>
            <input
              ref={inputRef}
              type="text"
              className="tp-rename-input"
              value={draft}
              maxLength={40}
              placeholder={original || '输入设备名称'}
              aria-label="设备名称"
              onChange={(e) => setDraft(e.target.value)}
            />
            {original && <div className="tp-rename-hint">默认名称：{original}</div>}
            <div className="tp-rename-actions">
              {customName && (
                <Button type="button" variant="ghost" size="sm" onClick={() => onSave('')}>
                  恢复默认
                </Button>
              )}
              <div className="tp-rename-actions-end">
                <Button type="button" variant="outline" size="sm" onClick={onClose}>
                  取消
                </Button>
                <Button type="submit" variant="default" size="sm">
                  保存
                </Button>
              </div>
            </div>
          </form>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

const LEGACY_IOS_MAC_ONLY_RE = /iPhone\s*\/\s*iPad\s*客户端接入需在\s*Mac\s*上使用/;

function isLegacyIosMacOnlyError(error: unknown): boolean {
  return LEGACY_IOS_MAC_ONLY_RE.test(message(error));
}

/** 「接入客户端」：复用统一的客户端分发弹窗，支持按需发现本机客户端、手动配置文件与批量应用。 */
function ClientLinks(props: {
  open: boolean;
  platform: Platform;
  device: string;
  deviceName: string;
  finalFocus: React.RefObject<HTMLButtonElement | null>;
  onClose: () => void;
  onLinked: (label: string, linked: boolean) => void;
}) {
  const { open, platform, device, deviceName, finalFocus, onClose, onLinked } = props;
  const { api, modelClients } = useBridge();
  const [rows, setRows] = React.useState<ClientLink[] | null>(null);
  const [launch, setLaunch] = React.useState<McpLaunchInfo | null>(null);
  const [error, setError] = React.useState('');

  const loadClients = React.useCallback(async () => {
    const [list, info] = await Promise.all([
      api.deviceConsole('clientLinks', { platform, device }),
      api.deviceConsole('mcpLaunch', { platform, device }).catch(() => null),
    ]);
    return {
      clients: (Array.isArray(list) ? list : []) as ClientLink[],
      launch:
        info &&
        typeof info === 'object' &&
        typeof (info as McpLaunchInfo).command === 'string' &&
        Array.isArray((info as McpLaunchInfo).args)
          ? (info as McpLaunchInfo)
          : null,
    };
  }, [api, platform, device]);

  React.useEffect(() => {
    if (!open) return;
    let closed = false;
    setRows(null);
    setLaunch(null);
    setError('');
    loadClients()
      .then((res) => {
        if (closed) return;
        setRows(res.clients);
        setLaunch(res.launch);
      })
      .catch((e) => !closed && setError(message(e)));
    return () => {
      closed = true;
    };
  }, [open, loadClients]);

  const items = React.useMemo<ClientDistributionItem[] | null>(() => {
    if (!rows) return null;
    const managed = new Set((modelClients || []).map(canonicalManagedClient));
    return rows.map((r) => ({
      id: r.id,
      label: r.label,
      icon: r.icon,
      managed: r.client ? managed.has(canonicalManagedClient(r.client)) : false,
      found: r.found,
      state: r.state,
      note: r.note,
      hint: r.hint,
      settings: r.settings,
      custom: r.custom,
    }));
  }, [rows, modelClients]);

  const snippet = React.useMemo(() => {
    const entry = launch?.entry || 'xwx-phone';
    const command = launch?.command || 'XwX Deck';
    const args = launch?.args || ['--device-mcp', platform, device];
    return JSON.stringify(
      {
        mcpServers: {
          [entry]: { command, args },
        },
      },
      null,
      2,
    );
  }, [launch, platform, device]);

  const handleApplyChanges = React.useCallback(
    async (
      changes: readonly ClientDistributionChange[],
    ): Promise<readonly ClientDistributionApplyResult[]> => {
      const results: ClientDistributionApplyResult[] = [];
      for (const change of changes) {
        try {
          let result: {
            hint?: string;
            clients?: ClientLink[];
          };
          result = (await api.deviceConsole('linkClient', {
            client: change.item.id,
            platform,
            device,
            linked: change.checked,
          })) as {
            hint?: string;
            clients?: ClientLink[];
          };
          if (Array.isArray(result?.clients)) {
            setRows(result.clients);
          }
          onLinked(change.item.label, change.checked);
          results.push({
            id: change.item.id,
            ok: true,
            hint: change.checked ? result?.hint || change.item.hint || '已接入' : '已移除',
          });
        } catch (e) {
          results.push({
            id: change.item.id,
            ok: false,
            error: message(e),
          });
        }
      }
      return results;
    },
    [api, platform, device, onLinked],
  );

  const handleRescan = React.useCallback(async () => {
    setError('');
    try {
      const res = await loadClients();
      setRows(res.clients);
      if (res.launch) setLaunch(res.launch);
    } catch (e) {
      setError(message(e));
    }
  }, [loadClients]);

  const handleBrowseFile = React.useCallback(async () => {
    const picked = await api.deviceConsole('chooseClientConfigFile');
    return typeof picked === 'string' && picked ? picked : null;
  }, [api]);

  const handleAddCustomFile = React.useCallback(
    async (filePath: string) => {
      const result = (await api.deviceConsole('linkCustomClient', {
        path: filePath,
        platform,
        device,
        linked: true,
      })) as {
        id?: string;
        label?: string;
        hint?: string;
        clients?: ClientLink[];
      };
      if (Array.isArray(result?.clients)) {
        setRows(result.clients);
      }
      onLinked(result?.label || filePath, true);
      return { id: result?.id, hint: result?.hint };
    },
    [api, platform, device, onLinked],
  );

  const handleCopySnippet = React.useCallback(
    async (text: string) => {
      if (api.copyText) {
        await api.copyText(text);
      } else {
        await navigator.clipboard?.writeText(text);
      }
    },
    [api],
  );

  return (
    <ClientDistributionDialog
      open={open}
      title="接入客户端"
      subject={deviceName}
      ariaLabel="接入客户端"
      finalFocus={finalFocus}
      onClose={onClose}
      items={items}
      error={error}
      errorSource="device-console:client-links"
      errorCode="device_client_links_failed"
      onRescan={handleRescan}
      onApplyChanges={handleApplyChanges}
      manualConfig={{
        pathLabel: '配置文件路径',
        pathPlaceholder: '选择或粘贴 JSON / TOML / YAML 配置文件路径',
        snippetLabel: '标准配置片段',
        snippet,
        onBrowseFile: handleBrowseFile,
        onAddCustomFile: handleAddCustomFile,
        onCopySnippet: handleCopySnippet,
      }}
      emptyFallbackAction={
        api.previewConfigurationImport
          ? {
              label: '导入配置',
              onClick: (trigger) => {
                onClose();
                openConfiguration(trigger, 'import');
              },
            }
          : undefined
      }
    />
  );
}
