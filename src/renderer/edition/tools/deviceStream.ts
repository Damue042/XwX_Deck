export interface DevicePoint {
  x: number;
  y: number;
}

export interface DeviceTouchCue {
  id: number;
  from: DevicePoint;
  to?: DevicePoint;
  kind: 'tap' | 'hold' | 'swipe';
  status: 'pending' | 'done' | 'failed';
}

export interface DeviceActiveTouch {
  from: DevicePoint;
  current: DevicePoint;
  held: boolean;
  moved: boolean;
}

export interface DeviceAgentTask {
  generation?: string;
  device: string;
  agent: string;
  title: string;
  state: string;
  /** AI 正在等待的审批或交还。 */
  ask?: { id: string; kind: 'approval' | 'handoff'; text: string; details?: string };
}

export function cleanDeviceReason(raw: string): string {
  let value = raw.trim();
  if (!value) return '';
  value = value.replace(/^(?:Error|错误)\s*[:：]\s*/i, '').trim();
  if ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith('“') && value.endsWith('”'))) {
    value = value.slice(1, -1).trim();
  }
  return value;
}

export function parseIosVersion(os?: string): [number, number] | null {
  const parts = (os || '').trim().split('.');
  const major = Number.parseInt(parts[0] || '', 10);
  if (!Number.isFinite(major) || major <= 0) return null;
  const minor = Number.parseInt(parts[1] || '0', 10);
  return [major, Number.isFinite(minor) ? minor : 0];
}

export function parseIosMajor(os?: string): number {
  return parseIosVersion(os)?.[0] ?? 0;
}

export function sameAgentTask(a: DeviceAgentTask | null, b: DeviceAgentTask | null): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return (
    a.generation === b.generation &&
    a.device === b.device &&
    a.agent === b.agent &&
    a.title === b.title &&
    a.state === b.state &&
    a.ask?.id === b.ask?.id &&
    a.ask?.kind === b.ask?.kind &&
    a.ask?.text === b.ask?.text &&
    a.ask?.details === b.ask?.details
  );
}

export function sameDeviceList<
  T extends {
    id: string;
    platform: string;
    name: string;
    model: string;
    productType?: string;
    brand?: string;
    osFamily?: string;
    harmonyOs?: string;
    apiVersion?: string;
    os: string;
    connection: string;
    endpoint?: string;
    state: string;
    setup: string;
    wirelessExpiresAt?: number;
  },
>(a: readonly T[], b: readonly T[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i];
    const y = b[i];
    if (
      x.id !== y.id ||
      x.platform !== y.platform ||
      x.name !== y.name ||
      x.model !== y.model ||
      x.productType !== y.productType ||
      x.brand !== y.brand ||
      x.osFamily !== y.osFamily ||
      x.harmonyOs !== y.harmonyOs ||
      x.apiVersion !== y.apiVersion ||
      x.os !== y.os ||
      x.connection !== y.connection ||
      x.endpoint !== y.endpoint ||
      x.state !== y.state ||
      x.setup !== y.setup ||
      x.wirelessExpiresAt !== y.wirelessExpiresAt
    ) {
      return false;
    }
  }
  return true;
}

export function pointerToDevicePoint(e: {
  clientX: number;
  clientY: number;
  currentTarget: { getBoundingClientRect(): DOMRect };
}): DevicePoint {
  const r = e.currentTarget.getBoundingClientRect();
  return {
    x: Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)),
    y: Math.min(1, Math.max(0, (e.clientY - r.top) / r.height)),
  };
}

export function deviceFingerDistance(a: DevicePoint, b: DevicePoint, canvas: HTMLCanvasElement): number {
  const bounds = canvas.getBoundingClientRect();
  return Math.hypot((a.x - b.x) * bounds.width, (a.y - b.y) * bounds.height);
}

export interface DeviceVideoStreamOptions {
  readonly canvas: HTMLCanvasElement | (() => HTMLCanvasElement | null);
  readonly relay: string;
  readonly deviceId: string;
  readonly preferVideo: boolean;
  readonly maxRetries?: number;
  readonly onConnecting: (resume?: boolean) => void;
  readonly onLive: () => void;
  readonly onFrameSize: (width: number, height: number) => void;
  readonly onServerReason: (cleanedReason: string, raw: string) => void;
  readonly onDecodeError: (error: unknown) => void;
  readonly onDisconnected: () => void;
  readonly onCleanup?: () => void;
}

/**
 * Shared WebSocket + WebCodecs H.264 / ImageBitmap live mirror controller
 * used by both DeviceConsole and DeviceFloatWindow.
 * Notifies onLive() once per connection/canvas instead of firing setState on every video frame.
 */
export function startDeviceVideoStream(options: DeviceVideoStreamOptions): () => void {
  const {
    canvas,
    relay,
    deviceId,
    preferVideo,
    maxRetries,
    onConnecting,
    onLive,
    onFrameSize,
    onServerReason,
    onDecodeError,
    onDisconnected,
    onCleanup,
  } = options;
  const getCanvas = typeof canvas === 'function' ? canvas : () => canvas;
  if (typeof canvas !== 'function' && !canvas.getContext('2d')) return () => {};

  let closed = false;
  let socket: WebSocket | undefined;
  let timer = 0;
  let useVideo = preferVideo && typeof VideoDecoder !== 'undefined';
  let decoder: VideoDecoder | undefined;
  let latest: Blob | null = null;
  let drawing = false;
  let liveNotified = false;
  let lastCanvas: HTMLCanvasElement | null = null;
  let retries = 0;

  function paint(image: CanvasImageSource, width: number, height: number) {
    if (closed) return;
    const target = getCanvas();
    const ctx = target?.getContext('2d');
    if (!target || !ctx) return;
    if (lastCanvas !== target) {
      lastCanvas = target;
      liveNotified = false;
    }
    if (target.width !== width || target.height !== height) {
      target.width = width;
      target.height = height;
      onFrameSize(width, height);
    }
    ctx.drawImage(image, 0, 0);
    if (!liveNotified) {
      liveNotified = true;
      onLive();
    }
  }

  async function draw() {
    if (drawing) return;
    drawing = true;
    try {
      while (latest && !closed) {
        const frame = latest;
        latest = null;
        if (!getCanvas()) continue;
        const image = await createImageBitmap(frame);
        paint(image, image.width, image.height);
        image.close();
      }
    } catch (error) {
      if (!closed) {
        liveNotified = false;
        onDecodeError(error);
      }
    } finally {
      drawing = false;
    }
  }

  function connect(resume = false) {
    let retryable = true;
    liveNotified = false;
    onConnecting(resume);
    socket = new WebSocket(
      `${relay}&device=${encodeURIComponent(deviceId)}${useVideo ? '&codec=h264' : ''}${resume ? '&resume=1' : ''}`,
    );
    if (useVideo) {
      socket.binaryType = 'arraybuffer';
      decoder = new VideoDecoder({
        output(frame) {
          try {
            paint(frame, frame.displayWidth, frame.displayHeight);
          } finally {
            frame.close();
          }
        },
        error() {
          useVideo = false;
          socket?.close();
        },
      });
    }
    socket.onmessage = (event) => {
      if (typeof event.data === 'string') {
        let rawReason = event.data;
        retryable = false;
        try {
          const detail = JSON.parse(rawReason) as { reason?: unknown; retryable?: unknown };
          if (typeof detail?.reason === 'string') {
            rawReason = detail.reason;
            retryable = detail.retryable === true;
          }
        } catch {
          /* 旧工具直接返回纯文本原因。 */
        }
        liveNotified = false;
        const cleaned = cleanDeviceReason(rawReason);
        onServerReason(cleaned, rawReason);
        return;
      }
      if (event.data instanceof ArrayBuffer && decoder) {
        retries = 0;
        const data = new Uint8Array(event.data);
        const key = data.length > 7 && (data[4] & 31) === 7;
        try {
          if (key) {
            const profile = Array.from(data.subarray(5, 8), (n) => n.toString(16).padStart(2, '0')).join('');
            decoder.configure({ codec: `avc1.${profile}`, optimizeForLatency: true });
          }
          if (decoder.state === 'configured') {
            decoder.decode(
              new EncodedVideoChunk({
                type: key ? 'key' : 'delta',
                timestamp: Math.round(performance.now() * 1000),
                data,
              }),
            );
          }
        } catch {
          useVideo = false;
          socket?.close();
        }
        return;
      }
      retries = 0;
      if (getCanvas()) {
        latest = event.data as Blob;
        void draw();
      }
    };
    socket.onclose = () => {
      if (decoder && decoder.state !== 'closed') decoder.close();
      decoder = undefined;
      if (closed) return;
      liveNotified = false;
      const limit = maxRetries ?? Number.POSITIVE_INFINITY;
      if (retryable && retries < limit) {
        retries += 1;
        if (maxRetries !== undefined) {
          onConnecting(true);
        } else {
          onDisconnected();
        }
        timer = window.setTimeout(() => connect(true), 1800);
      } else {
        onDisconnected();
      }
    };
  }

  connect();
  return () => {
    closed = true;
    latest = null;
    window.clearTimeout(timer);
    if (decoder && decoder.state !== 'closed') decoder.close();
    decoder = undefined;
    socket?.close();
    onCleanup?.();
  };
}
