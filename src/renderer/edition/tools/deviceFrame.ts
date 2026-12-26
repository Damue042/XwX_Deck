/**
 * 参数化真机外框几何引擎（纯代码计算，无内置位图、无屏内刘海/灵动岛/挖孔遮挡）。
 *
 * 数据来源：
 * - Apple iPhone / iPad：按 ProductType 与机型名匹配精确硬件家族（圆角比例参考 BezelKit / Apple 设计规格）。
 * - Android：优先采用真机 `adb shell dumpsys display` 上报的四角物理圆角半径与屏幕尺寸；
 *   并结合机型/品牌/实时宽高比识别直板、方正旗舰、大折叠（展开/外屏）、小折叠（展开/外屏）、三折叠和平板形态。
 */

export interface DeviceDisplayMetrics {
  readonly width: number;
  readonly height: number;
  /** 四角物理圆角半径（px）：[topLeft, topRight, bottomRight, bottomLeft] */
  readonly corners: readonly [number, number, number, number];
  readonly brand?: string;
}

export type DeviceFormFactor =
  | 'iphone-modern'
  | 'iphone-classic'
  | 'ipad-modern'
  | 'ipad-classic'
  | 'android-bar'
  | 'android-boxy'
  | 'android-tablet'
  | 'fold-book-open'
  | 'fold-book-cover'
  | 'fold-flip-open'
  | 'fold-flip-cover'
  | 'fold-trifold-open';

export type FrameFinish = 'titanium' | 'aluminum' | 'graphite';

export type FrameSide = 'left' | 'right' | 'top' | 'bottom';

export interface FrameButton {
  readonly side: FrameSide;
  /** 按钮中心沿该边的位置比例（0..1），基于自然竖屏方向定义，横屏时自动旋转。 */
  readonly pos: number;
  /** 按钮长度占对应边长的比例。 */
  readonly len: number;
  readonly kind: 'power' | 'volume' | 'mute' | 'action' | 'camera';
}

export interface FrameHinge {
  /** 折叠铰链外框装饰形态：全部绘制在机身外框边缘，绝不侵占屏幕显示区域。 */
  readonly kind: 'vertical-split' | 'horizontal-split' | 'left-spine' | 'top-spine' | 'trifold-split';
  /** 铰链节点沿主轴的位置比例（如 [0.5] 或三折叠 [0.333, 0.667]）。 */
  readonly positions: readonly number[];
}

export interface ResolvedFrameGeometry {
  readonly formFactor: DeviceFormFactor;
  readonly label: string;
  readonly landscape: boolean;
  /** 当前朝向下，屏幕内四角圆角占 min(screenW, screenH) 的比例：[tl, tr, br, bl]。 */
  readonly screenCornerRatio: readonly [number, number, number, number];
  /** 是否使用连续曲率（Squircle）。经典直角屏为 false。 */
  readonly squircle: boolean;
  /** 当前朝向下，四边外框黑边宽度占 min(screenW, screenH) 的比例：[top, right, bottom, left]。 */
  readonly bezelRatio: readonly [number, number, number, number];
  /** 黑边单边像素上下限 [minPx, maxPx]，确保极小缩放不糊、极大缩放不厚重。 */
  readonly bezelPxRange: readonly [number, number];
  /** 经典 Home 键机型在外部额头/下巴绘制极克制听筒与 Home 环（仅位于外部边框内）。 */
  readonly classicHomeEdge?: FrameSide;
  readonly classicEarpieceEdge?: FrameSide;
  readonly finish: FrameFinish;
  /** 已按当前横竖屏朝向旋转后的外部侧边按键。 */
  readonly buttons: readonly FrameButton[];
  /** 已按当前横竖屏朝向旋转后的折叠屏铰链外框特征。 */
  readonly hinge?: FrameHinge;
}

export interface DeviceFrameInput {
  readonly platform: string;
  readonly model?: string;
  readonly productType?: string;
  readonly name?: string;
  readonly brand?: string;
  readonly screenWidth: number;
  readonly screenHeight: number;
  readonly displayMetrics?: DeviceDisplayMetrics | null;
}

const IPHONE_PRO_NARROW_BUTTONS: readonly FrameButton[] = [
  { side: 'left', pos: 0.175, len: 0.044, kind: 'action' },
  { side: 'left', pos: 0.258, len: 0.072, kind: 'volume' },
  { side: 'left', pos: 0.348, len: 0.072, kind: 'volume' },
  { side: 'right', pos: 0.285, len: 0.105, kind: 'power' },
  { side: 'right', pos: 0.675, len: 0.068, kind: 'camera' },
];

const IPHONE_MODERN_BUTTONS: readonly FrameButton[] = [
  { side: 'left', pos: 0.175, len: 0.04, kind: 'mute' },
  { side: 'left', pos: 0.258, len: 0.072, kind: 'volume' },
  { side: 'left', pos: 0.348, len: 0.072, kind: 'volume' },
  { side: 'right', pos: 0.29, len: 0.105, kind: 'power' },
];

const IPHONE_CLASSIC_BUTTONS: readonly FrameButton[] = [
  { side: 'left', pos: 0.17, len: 0.036, kind: 'mute' },
  { side: 'left', pos: 0.25, len: 0.068, kind: 'volume' },
  { side: 'left', pos: 0.335, len: 0.068, kind: 'volume' },
  { side: 'right', pos: 0.255, len: 0.075, kind: 'power' },
];

const IPAD_BUTTONS: readonly FrameButton[] = [
  { side: 'top', pos: 0.87, len: 0.085, kind: 'power' },
  { side: 'right', pos: 0.135, len: 0.055, kind: 'volume' },
  { side: 'right', pos: 0.205, len: 0.055, kind: 'volume' },
];

const ANDROID_RIGHT_BUTTONS: readonly FrameButton[] = [
  { side: 'right', pos: 0.25, len: 0.125, kind: 'volume' },
  { side: 'right', pos: 0.415, len: 0.072, kind: 'power' },
];

const PIXEL_BUTTONS: readonly FrameButton[] = [
  { side: 'right', pos: 0.245, len: 0.068, kind: 'power' },
  { side: 'right', pos: 0.375, len: 0.118, kind: 'volume' },
];

const ANDROID_TABLET_BUTTONS: readonly FrameButton[] = [
  { side: 'top', pos: 0.14, len: 0.065, kind: 'power' },
  { side: 'right', pos: 0.16, len: 0.105, kind: 'volume' },
];

const FOLD_BOOK_BUTTONS: readonly FrameButton[] = [
  { side: 'right', pos: 0.27, len: 0.13, kind: 'volume' },
  { side: 'right', pos: 0.44, len: 0.085, kind: 'power' },
];

const FOLD_FLIP_BUTTONS: readonly FrameButton[] = [
  { side: 'right', pos: 0.25, len: 0.105, kind: 'volume' },
  { side: 'right', pos: 0.38, len: 0.068, kind: 'power' },
];

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function rotateSideCCW(side: FrameSide): FrameSide {
  // 手机逆时针旋转 90° 进入常见横屏（左侧变底边，右侧变顶边，顶边变左边，底边变右边）。
  switch (side) {
    case 'top': return 'left';
    case 'left': return 'bottom';
    case 'bottom': return 'right';
    case 'right': return 'top';
  }
}

function rotateButtonCCW(btn: FrameButton): FrameButton {
  const nextSide = rotateSideCCW(btn.side);
  // 逆时针 90°：原 left(从上到下) -> bottom(从左到右)；原 right(从上到下) -> top(从左到右)；
  // 原 top(从左到右) -> left(从下到上)；原 bottom(从左到右) -> right(从下到上)。
  const invert = btn.side === 'top' || btn.side === 'bottom';
  return {
    ...btn,
    side: nextSide,
    pos: invert ? 1 - btn.pos : btn.pos,
  };
}

function rotateBezelCCW(bezel: readonly [number, number, number, number]): readonly [number, number, number, number] {
  const [top, right, bottom, left] = bezel;
  // top->left, left->bottom, bottom->right, right->top
  return [right, bottom, left, top];
}

function rotateCornersCCW(corners: readonly [number, number, number, number]): readonly [number, number, number, number] {
  const [tl, tr, br, bl] = corners;
  // 逆时针 90°：原 tr->tl, br->tr, bl->br, tl->bl
  return [tr, br, bl, tl];
}

function rotateHingeCCW(hinge: FrameHinge): FrameHinge {
  switch (hinge.kind) {
    case 'vertical-split':
      return { kind: 'horizontal-split', positions: hinge.positions };
    case 'horizontal-split':
      return { kind: 'vertical-split', positions: hinge.positions };
    case 'left-spine':
      return { kind: 'top-spine', positions: hinge.positions };
    case 'top-spine':
      return { kind: 'left-spine', positions: hinge.positions };
    case 'trifold-split':
      return hinge;
  }
}

interface PortraitSpec {
  formFactor: DeviceFormFactor;
  label: string;
  screenCornerRatio: readonly [number, number, number, number];
  squircle: boolean;
  bezelRatio: readonly [number, number, number, number];
  bezelPxRange: readonly [number, number];
  classicHome?: boolean;
  finish: FrameFinish;
  buttons: readonly FrameButton[];
  hinge?: FrameHinge;
  /** 若为 true，说明圆角比例已按当前实时朝向取自系统真机数据，横屏时不再二次旋转圆角。 */
  cornersAlreadyOriented?: boolean;
  /** 若为 true，说明默认形态本身即为横屏（如三折叠完全展开），按键与铰链已按横屏排布。 */
  nativeLandscape?: boolean;
}

function resolveAppleSpec(idText: string, shortRatio: number): PortraitSpec {
  const text = idText.toLowerCase();
  const isIpad = /\bipad\b|ipad\d/.test(text) || shortRatio >= 0.62;
  if (isIpad) {
    const classicIpad =
      /ipad\s*\((?:[5-9](?:th|st|nd|rd)?\s*gen|[5-9]\b)|ipad\s*mini\s*\(5|ipad\s*air\s*\(3|ipad(?:11,[1-467]|12,[12]|7,)/.test(text);
    if (classicIpad) {
      return {
        formFactor: 'ipad-classic',
        label: 'iPad',
        screenCornerRatio: [0, 0, 0, 0],
        squircle: false,
        bezelRatio: [0.088, 0.036, 0.088, 0.036],
        bezelPxRange: [5, 22],
        classicHome: true,
        finish: 'aluminum',
        buttons: IPAD_BUTTONS,
      };
    }
    const isMini = /mini|ipad14,[12]|ipad16,[12]/.test(text);
    const corner = isMini ? 0.03 : 0.024;
    return {
      formFactor: 'ipad-modern',
      label: isMini ? 'iPad mini' : 'iPad',
      screenCornerRatio: [corner, corner, corner, corner],
      squircle: true,
      bezelRatio: [0.034, 0.034, 0.034, 0.034],
      bezelPxRange: [5, 14],
      finish: 'aluminum',
      buttons: IPAD_BUTTONS,
    };
  }

  // Classic Home-button iPhone (SE 2/3, 8, 7, 6s)
  if (/iphone\s*(?:se|[6-8]\b)|iphone1[02],8|iphone14,6|iphone(?:8|9|10),[1-6]/.test(text) || shortRatio >= 0.54) {
    return {
      formFactor: 'iphone-classic',
      label: 'iPhone SE',
      screenCornerRatio: [0, 0, 0, 0],
      squircle: false,
      bezelRatio: [0.115, 0.036, 0.115, 0.036],
      bezelPxRange: [4, 24],
      classicHome: true,
      finish: 'aluminum',
      buttons: IPHONE_CLASSIC_BUTTONS,
    };
  }

  // Ultra-slim bezel iPhones: iPhone 16 Pro / Pro Max, iPhone 17 family, iPhone Air
  if (
    /iphone\s*16\s*pro|iphone\s*17|iphone\s*air|iphone17,[12]|iphone18,[1-5]/.test(text)
  ) {
    const isMax = /max|iphone17,2|iphone18,2/.test(text);
    const r = isMax ? 0.141 : 0.154;
    return {
      formFactor: 'iphone-modern',
      label: 'iPhone',
      screenCornerRatio: [r, r, r, r],
      squircle: true,
      bezelRatio: [0.022, 0.022, 0.022, 0.022],
      bezelPxRange: [3, 8],
      finish: 'titanium',
      buttons: IPHONE_PRO_NARROW_BUTTONS,
    };
  }

  // iPhone 15 / 16 (standard / Plus / 15 Pro / 16e) & 14 Pro
  if (/iphone\s*1[56]|iphone\s*14\s*pro|iphone15,[2-5]|iphone16,[12]|iphone17,[3-5]/.test(text)) {
    const isBig = /max|plus|iphone15,[35]|iphone16,2|iphone17,4/.test(text);
    const isProOr16 = /pro|iphone\s*16|iphone16,|iphone17,[34]/.test(text);
    const r = isBig ? 0.128 : 0.14;
    return {
      formFactor: 'iphone-modern',
      label: 'iPhone',
      screenCornerRatio: [r, r, r, r],
      squircle: true,
      bezelRatio: [0.026, 0.026, 0.026, 0.026],
      bezelPxRange: [3, 9],
      finish: isProOr16 ? 'titanium' : 'aluminum',
      buttons: /iphone\s*16|iphone17,[34]/.test(text) ? IPHONE_PRO_NARROW_BUTTONS : IPHONE_MODERN_BUTTONS,
    };
  }

  // iPhone 12 / 13 / 14 / 11 / X / XS / XR
  const isLegacyRounded = /iphone\s*(?:x|11)\b|iphone1[12],/.test(text);
  const r = isLegacyRounded ? 0.102 : 0.122;
  const bezel = isLegacyRounded ? 0.034 : 0.028;
  return {
    formFactor: 'iphone-modern',
    label: 'iPhone',
    screenCornerRatio: [r, r, r, r],
    squircle: true,
    bezelRatio: [bezel, bezel, bezel, bezel],
    bezelPxRange: [3.5, 10],
    finish: 'aluminum',
    buttons: IPHONE_MODERN_BUTTONS,
  };
}

function measuredCornerRatios(
  metrics: DeviceDisplayMetrics | null | undefined,
  screenWidth: number,
  screenHeight: number,
): readonly [number, number, number, number] | null {
  if (!metrics || metrics.width <= 0 || metrics.height <= 0) return null;
  const [tl, tr, br, bl] = metrics.corners;
  if (tl === 0 && tr === 0 && br === 0 && bl === 0) return null;
  // 若真机方向与 metrics 尺寸（或旋转后）吻合，按短边归一化计算精确圆角比例。
  const sameSize =
    (Math.abs(metrics.width - screenWidth) <= 16 && Math.abs(metrics.height - screenHeight) <= 16) ||
    screenWidth <= 0 ||
    screenHeight <= 0;
  const rotatedSize =
    Math.abs(metrics.width - screenHeight) <= 16 && Math.abs(metrics.height - screenWidth) <= 16;
  if (!sameSize && !rotatedSize) return null;
  const minDim = Math.min(metrics.width, metrics.height);
  const ratios: [number, number, number, number] = [
    clamp(tl / minDim, 0, 0.165),
    clamp(tr / minDim, 0, 0.165),
    clamp(br / minDim, 0, 0.165),
    clamp(bl / minDim, 0, 0.165),
  ];
  return sameSize ? ratios : rotateCornersCCW(ratios);
}

function resolveAndroidSpec(
  idText: string,
  shortRatio: number,
  screenWidth: number,
  screenHeight: number,
  metrics?: DeviceDisplayMetrics | null,
): PortraitSpec {
  const text = idText.toLowerCase();
  const measured = measuredCornerRatios(metrics, screenWidth, screenHeight);
  const hasAsymmetricCorners =
    measured !== null && Math.max(...measured) - Math.min(...measured) > 0.025;

  // 1. 三折叠（如 HUAWEI Mate XT）
  const isTriFold = /mate\s*xt|grl-al|trifold|tri-fold/.test(text);
  if (isTriFold && shortRatio >= 0.65) {
    return {
      formFactor: 'fold-trifold-open',
      label: '三折叠屏',
      screenCornerRatio: measured ?? [0.026, 0.026, 0.026, 0.026],
      squircle: true,
      bezelRatio: [0.018, 0.018, 0.018, 0.018],
      bezelPxRange: [3, 8],
      finish: 'titanium',
      buttons: FOLD_BOOK_BUTTONS,
      hinge: { kind: 'trifold-split', positions: [0.333, 0.667] },
      cornersAlreadyOriented: measured !== null,
      nativeLandscape: true,
    };
  }

  // 2. 小折叠（Flip / Pocket / Razr）
  const isFlip =
    /\bflip\b|z\s*flip|mix\s*flip|pocket\s*[2s]?|razr|sm-f7\d\d|magic\s*v\s*flip|nova\s*flip|find\s*n\d?\s*flip|x\s*flip|2405cpx3|pht110/.test(text);
  if (isFlip) {
    if (shortRatio >= 0.68) {
      return {
        formFactor: 'fold-flip-cover',
        label: '折叠外屏',
        screenCornerRatio: measured ?? [0.085, 0.085, 0.085, 0.085],
        squircle: true,
        bezelRatio: [0.048, 0.032, 0.032, 0.032],
        bezelPxRange: [4, 12],
        finish: 'aluminum',
        buttons: FOLD_FLIP_BUTTONS,
        hinge: { kind: 'top-spine', positions: [0.5] },
        cornersAlreadyOriented: measured !== null,
      };
    }
    return {
      formFactor: 'fold-flip-open',
      label: '小折叠屏',
      screenCornerRatio: measured ?? [0.095, 0.095, 0.095, 0.095],
      squircle: true,
      bezelRatio: [0.024, 0.024, 0.024, 0.024],
      bezelPxRange: [3, 8],
      finish: 'aluminum',
      buttons: FOLD_FLIP_BUTTONS,
      hinge: { kind: 'horizontal-split', positions: [0.5] },
      cornersAlreadyOriented: measured !== null,
    };
  }

  // 3. 大折叠（Book-style: Galaxy Z Fold, Huawei Mate X, Xiaomi MIX Fold, OPPO Find N, vivo X Fold, Honor Magic V, Pixel Fold, Pura X）
  const isBookFold =
    /\bfold\b|mate\s*x\d|magic\s*v[s\d]|find\s*n\d|mix\s*fold|x\s*fold|pixel\s*fold|pura\s*x|sm-f9\d\d|pfum|pgu110|v2229|v2303|v2337|2308cpxd|24072px7/.test(text);
  // 未知型号但分辨率接近 1:1（0.80..1.0），在 Android 上基本只有大折叠展开态。
  const looksUnfoldedSquare = !/\bpad\b|\btab\b/.test(text) && shortRatio >= 0.8;
  if (isBookFold || looksUnfoldedSquare) {
    if (shortRatio >= 0.68) {
      return {
        formFactor: 'fold-book-open',
        label: '折叠展开屏',
        screenCornerRatio: measured ?? [0.032, 0.032, 0.032, 0.032],
        squircle: true,
        bezelRatio: [0.02, 0.02, 0.02, 0.02],
        bezelPxRange: [3.5, 9],
        finish: 'titanium',
        buttons: FOLD_BOOK_BUTTONS,
        hinge: { kind: 'vertical-split', positions: [0.5] },
        cornersAlreadyOriented: measured !== null,
      };
    }
    // 折叠态外屏（窄屏 + 左侧金属铰链脊）
    return {
      formFactor: 'fold-book-cover',
      label: '折叠外屏',
      screenCornerRatio: measured ?? [0.045, 0.095, 0.095, 0.045],
      squircle: true,
      bezelRatio: [0.024, 0.022, 0.024, 0.046],
      bezelPxRange: [3, 12],
      finish: 'titanium',
      buttons: FOLD_BOOK_BUTTONS,
      hinge: { kind: 'left-spine', positions: [0.5] },
      cornersAlreadyOriented: measured !== null,
    };
  }

  // 若未知型号却回报了明显非对称圆角（如某些折叠外屏），也按折叠外屏呈现。
  if (hasAsymmetricCorners && shortRatio < 0.48) {
    return {
      formFactor: 'fold-book-cover',
      label: '折叠外屏',
      screenCornerRatio: measured!,
      squircle: true,
      bezelRatio: [0.024, 0.022, 0.024, 0.044],
      bezelPxRange: [3, 12],
      finish: 'titanium',
      buttons: FOLD_BOOK_BUTTONS,
      hinge: { kind: 'left-spine', positions: [0.5] },
      cornersAlreadyOriented: true,
    };
  }

  // 4. Android 平板
  if (/\bpad\b|\btab\b|matepad|xiaoxin|mipad/.test(text) || shortRatio >= 0.58) {
    return {
      formFactor: 'android-tablet',
      label: 'Android 平板',
      screenCornerRatio: measured ?? [0.032, 0.032, 0.032, 0.032],
      squircle: true,
      bezelRatio: [0.032, 0.032, 0.032, 0.032],
      bezelPxRange: [5, 13],
      finish: 'aluminum',
      buttons: ANDROID_TABLET_BUTTONS,
      cornersAlreadyOriented: measured !== null,
    };
  }

  // 5. 方正硬朗旗舰（Samsung S22–S25 Ultra / RedMagic / Sony Xperia）
  const isBoxy =
    /s2[2-6]\s*ultra|sm-s9[0-4]8|redmagic|nx7\d\d|xperia/.test(text) ||
    (measured !== null && Math.max(...measured) <= 0.035);
  if (isBoxy) {
    return {
      formFactor: 'android-boxy',
      label: 'Android',
      screenCornerRatio: measured ?? [0.022, 0.022, 0.022, 0.022],
      squircle: false,
      bezelRatio: [0.021, 0.02, 0.023, 0.02],
      bezelPxRange: [3, 8],
      finish: 'titanium',
      buttons: ANDROID_RIGHT_BUTTONS,
      cornersAlreadyOriented: measured !== null,
    };
  }

  // 6. 常规直板 Android 全面屏（Pixel / 小米 / Redmi / 华为 / 荣耀 / OPPO / vivo / 一加 / 三星）
  const isPixel = /\bpixel\b/.test(text);
  const defaultCorner = isPixel ? 0.115 : 0.095;
  return {
    formFactor: 'android-bar',
    label: 'Android',
    screenCornerRatio: measured ?? [defaultCorner, defaultCorner, defaultCorner, defaultCorner],
    squircle: true,
    bezelRatio: [0.023, 0.022, 0.027, 0.022],
    bezelPxRange: [3, 9],
    finish: 'graphite',
    buttons: isPixel ? PIXEL_BUTTONS : ANDROID_RIGHT_BUTTONS,
    cornersAlreadyOriented: measured !== null,
  };
}

/**
 * 解析当前设备的参数化外框几何。
 */
export function resolveDeviceFrame(input: DeviceFrameInput): ResolvedFrameGeometry {
  const width = input.screenWidth > 0 ? input.screenWidth : 393;
  const height = input.screenHeight > 0 ? input.screenHeight : 852;
  const landscape = width > height;
  const shortRatio = Math.min(width, height) / Math.max(width, height);
  const idText = [input.productType, input.model, input.name, input.brand, input.displayMetrics?.brand]
    .filter(Boolean)
    .join(' ');

  const portrait =
    input.platform === 'ios'
      ? resolveAppleSpec(idText, shortRatio)
      : resolveAndroidSpec(idText, shortRatio, width, height, input.displayMetrics);

  const rotateLayout = portrait.nativeLandscape ? !landscape : landscape;
  const screenCornerRatio =
    rotateLayout && !portrait.cornersAlreadyOriented
      ? rotateCornersCCW(portrait.screenCornerRatio)
      : portrait.screenCornerRatio;
  const bezelRatio = rotateLayout ? rotateBezelCCW(portrait.bezelRatio) : portrait.bezelRatio;
  const buttons = rotateLayout ? portrait.buttons.map(rotateButtonCCW) : portrait.buttons;
  const hinge = portrait.hinge ? (rotateLayout ? rotateHingeCCW(portrait.hinge) : portrait.hinge) : undefined;

  return {
    formFactor: portrait.formFactor,
    label: portrait.label,
    landscape,
    screenCornerRatio,
    squircle: portrait.squircle,
    bezelRatio,
    bezelPxRange: portrait.bezelPxRange,
    classicHomeEdge: portrait.classicHome ? (landscape ? 'right' : 'bottom') : undefined,
    classicEarpieceEdge: portrait.classicHome ? (landscape ? 'left' : 'top') : undefined,
    finish: portrait.finish,
    buttons,
    hinge,
  };
}

export interface ComputedFrameLayout {
  readonly screenWidth: number;
  readonly screenHeight: number;
  readonly bezel: readonly [number, number, number, number];
  readonly outerWidth: number;
  readonly outerHeight: number;
  readonly innerRadii: readonly [number, number, number, number];
  readonly outerRadii: readonly [number, number, number, number];
}

/**
 * 根据目标屏幕尺寸（px）计算精确同心内外圆角与边框厚度。
 */
export function computeFrameLayout(
  geometry: ResolvedFrameGeometry,
  screenWidth: number,
  screenHeight: number,
): ComputedFrameLayout {
  const sw = Math.max(100, Math.round(screenWidth));
  const sh = Math.max(100, Math.round(screenHeight));
  const shortSide = Math.min(sw, sh);
  const [minB, maxB] = geometry.bezelPxRange;

  const bezel: [number, number, number, number] = [
    Math.round(clamp(shortSide * geometry.bezelRatio[0], minB, maxB)),
    Math.round(clamp(shortSide * geometry.bezelRatio[1], minB, maxB)),
    Math.round(clamp(shortSide * geometry.bezelRatio[2], minB, maxB)),
    Math.round(clamp(shortSide * geometry.bezelRatio[3], minB, maxB)),
  ];

  const [bt, br, bb, bl] = bezel;
  const innerRadii: [number, number, number, number] = [
    Math.round(shortSide * geometry.screenCornerRatio[0]),
    Math.round(shortSide * geometry.screenCornerRatio[1]),
    Math.round(shortSide * geometry.screenCornerRatio[2]),
    Math.round(shortSide * geometry.screenCornerRatio[3]),
  ];

  // 同心圆角公式：outerR = innerR + adjacentBezel（经典直角屏给自然机身外圆角）。
  const outerRadii: [number, number, number, number] = [
    innerRadii[0] > 0 ? innerRadii[0] + Math.round((bt + bl) / 2) : Math.round(clamp(shortSide * 0.082, 10, 26)),
    innerRadii[1] > 0 ? innerRadii[1] + Math.round((bt + br) / 2) : Math.round(clamp(shortSide * 0.082, 10, 26)),
    innerRadii[2] > 0 ? innerRadii[2] + Math.round((bb + br) / 2) : Math.round(clamp(shortSide * 0.082, 10, 26)),
    innerRadii[3] > 0 ? innerRadii[3] + Math.round((bb + bl) / 2) : Math.round(clamp(shortSide * 0.082, 10, 26)),
  ];

  return {
    screenWidth: sw,
    screenHeight: sh,
    bezel,
    outerWidth: sw + bl + br,
    outerHeight: sh + bt + bb,
    innerRadii,
    outerRadii,
  };
}

/**
 * 给定可用视口宽高，计算「适应窗口（Fit）」时的最佳屏幕宽高（含外框不溢出视口）。
 */
export function computeFitScreenSize(
  geometry: ResolvedFrameGeometry,
  aspect: number,
  viewportWidth: number,
  viewportHeight: number,
  maxLongSide = 960,
): { width: number; height: number } {
  const safeAspect = aspect > 0.15 && aspect < 6 ? aspect : 9 / 19.4;
  // 先扣除左右/上下外部按键和呼吸留白（左右各 10 px，上下各 8 px）
  const availW = Math.max(140, viewportWidth - 20);
  const availH = Math.max(180, viewportHeight - 16);

  // 估算外框占比，通过两轮收敛算出精确不溢出的屏幕尺寸。
  let screenH = Math.min(availH, availW / safeAspect);
  let screenW = screenH * safeAspect;
  for (let i = 0; i < 3; i++) {
    const layout = computeFrameLayout(geometry, screenW, screenH);
    const padX = layout.bezel[1] + layout.bezel[3];
    const padY = layout.bezel[0] + layout.bezel[2];
    const nextH = Math.min(Math.max(120, availH - padY), Math.max(120, availW - padX) / safeAspect);
    const nextW = nextH * safeAspect;
    screenW = nextW;
    screenH = nextH;
  }

  // 避免超大 4K 屏下默认撑得过巨，同时比旧版 320/640 宽裕得多。
  const longSide = Math.max(screenW, screenH);
  if (longSide > maxLongSide) {
    const k = maxLongSide / longSide;
    screenW *= k;
    screenH *= k;
  }
  return { width: Math.round(screenW), height: Math.round(screenH) };
}
