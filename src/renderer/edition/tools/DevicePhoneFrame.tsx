import * as React from 'react';
import {
  computeFrameLayout,
  type FrameButton,
  type FrameHinge,
  type ResolvedFrameGeometry,
} from './deviceFrame';

export const MIN_STAGE_SCALE = 0.55;
export const MAX_STAGE_SCALE = 2.2;

type HandleSpec = {
  readonly id: 'nw' | 'ne' | 'sw' | 'se' | 'w' | 'e' | 's';
  readonly dirX: -1 | 0 | 1;
  readonly dirY: -1 | 0 | 1;
};

const RESIZE_HANDLES: readonly HandleSpec[] = [
  { id: 'nw', dirX: -1, dirY: -1 },
  { id: 'ne', dirX: 1, dirY: -1 },
  { id: 'sw', dirX: -1, dirY: 1 },
  { id: 'se', dirX: 1, dirY: 1 },
  { id: 'w', dirX: -1, dirY: 0 },
  { id: 'e', dirX: 1, dirY: 0 },
  { id: 's', dirX: 0, dirY: 1 },
];

function formatRadii(r: readonly [number, number, number, number]): string {
  return `${r[0]}px ${r[1]}px ${r[2]}px ${r[3]}px`;
}

function buttonStyle(btn: FrameButton): React.CSSProperties {
  const pct = `${(btn.pos * 100).toFixed(2)}%`;
  const len = `${(btn.len * 100).toFixed(2)}%`;
  if (btn.side === 'left' || btn.side === 'right') {
    return { top: pct, height: len };
  }
  return { left: pct, width: len };
}

function renderHingeMarks(hinge: FrameHinge | undefined): React.ReactNode {
  if (!hinge) return null;
  if (hinge.kind === 'vertical-split' || hinge.kind === 'trifold-split') {
    return hinge.positions.map((pos, index) => (
      <React.Fragment key={`v-${index}`}>
        <span
          className="tp-hw-hinge-cap"
          data-edge="top"
          style={{ left: `${(pos * 100).toFixed(2)}%` }}
          aria-hidden="true"
        />
        <span
          className="tp-hw-hinge-cap"
          data-edge="bottom"
          style={{ left: `${(pos * 100).toFixed(2)}%` }}
          aria-hidden="true"
        />
      </React.Fragment>
    ));
  }
  if (hinge.kind === 'horizontal-split') {
    return hinge.positions.map((pos, index) => (
      <React.Fragment key={`h-${index}`}>
        <span
          className="tp-hw-hinge-cap"
          data-edge="left"
          style={{ top: `${(pos * 100).toFixed(2)}%` }}
          aria-hidden="true"
        />
        <span
          className="tp-hw-hinge-cap"
          data-edge="right"
          style={{ top: `${(pos * 100).toFixed(2)}%` }}
          aria-hidden="true"
        />
      </React.Fragment>
    ));
  }
  if (hinge.kind === 'left-spine') {
    return <span className="tp-hw-hinge-spine" data-edge="left" aria-hidden="true" />;
  }
  return <span className="tp-hw-hinge-spine" data-edge="top" aria-hidden="true" />;
}

export interface DevicePhoneFrameProps {
  readonly geometry: ResolvedFrameGeometry;
  readonly screenWidth: number;
  readonly screenHeight: number;
  readonly fitWidth?: number;
  readonly fitHeight?: number;
  readonly scale?: number;
  readonly resizable?: boolean;
  readonly viewportRef?: React.RefObject<HTMLDivElement | null>;
  readonly onScaleChange?: (nextScale: number) => void;
  readonly onScaleCommit?: (nextScale: number) => void;
  readonly onResetScale?: () => void;
  readonly children: React.ReactNode;
}

export function DevicePhoneFrame({
  geometry,
  screenWidth,
  screenHeight,
  fitWidth,
  fitHeight,
  scale = 1,
  resizable = false,
  viewportRef,
  onScaleChange,
  onScaleCommit,
  onResetScale,
  children,
}: DevicePhoneFrameProps): React.ReactElement {
  const [resizing, setResizing] = React.useState(false);
  const [activeHandle, setActiveHandle] = React.useState<HandleSpec['id'] | ''>('');
  const dragRef = React.useRef<{
    pointerId: number;
    dirX: -1 | 0 | 1;
    dirY: -1 | 0 | 1;
    startX: number;
    startY: number;
    startScale: number;
    spanX: number;
    spanY: number;
    latestScale: number;
  } | null>(null);

  const layout = React.useMemo(
    () => computeFrameLayout(geometry, screenWidth, screenHeight),
    [geometry, screenWidth, screenHeight],
  );

  const baseW = fitWidth && fitWidth > 0 ? fitWidth : screenWidth;
  const baseH = fitHeight && fitHeight > 0 ? fitHeight : screenHeight;

  const onHandleDown = (spec: HandleSpec, e: React.PointerEvent<HTMLDivElement>) => {
    if (!resizable || e.button !== 0 || !onScaleChange) return;
    e.preventDefault();
    e.stopPropagation();
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      /* 忽略已释放的指针 */
    }
    const vp = viewportRef?.current;
    const overflowingX = !!vp && layout.outerWidth > vp.clientWidth - 20;
    const overflowingY = !!vp && layout.outerHeight > vp.clientHeight - 20;
    dragRef.current = {
      pointerId: e.pointerId,
      dirX: spec.dirX,
      dirY: spec.dirY,
      startX: e.clientX,
      startY: e.clientY,
      startScale: scale,
      spanX: overflowingX ? baseW : baseW / 2,
      spanY: overflowingY ? baseH : baseH / 2,
      latestScale: scale,
    };
    setResizing(true);
    setActiveHandle(spec.id);
  };

  const onHandleMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId || !onScaleChange) return;
    e.preventDefault();
    e.stopPropagation();
    const dx = e.clientX - drag.startX;
    const dy = e.clientY - drag.startY;
    const vx = drag.dirX * drag.spanX;
    const vy = drag.dirY * drag.spanY;
    const denom = vx * vx + vy * vy;
    if (denom <= 0) return;
    const deltaScale = (dx * vx + dy * vy) / denom;
    let next = Math.min(MAX_STAGE_SCALE, Math.max(MIN_STAGE_SCALE, drag.startScale + deltaScale));
    if (Math.abs(next - 1) < 0.03) next = 1;
    next = Math.round(next * 100) / 100;
    if (next !== drag.latestScale) {
      drag.latestScale = next;
      onScaleChange(next);
    }
  };

  const finishDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    dragRef.current = null;
    setResizing(false);
    setActiveHandle('');
    onScaleCommit?.(drag.latestScale);
  };

  const [bt, br, bb, bl] = layout.bezel;
  const aspect = layout.screenWidth / layout.screenHeight;
  const shape = geometry.landscape
    ? aspect > 1.65
      ? 'landscape-wide'
      : 'landscape'
    : aspect >= 0.62
      ? 'wide'
      : aspect >= 0.54
        ? 'classic'
        : aspect < 0.43
          ? 'narrow'
          : 'bar';
  const frameStyle = {
    width: `${layout.outerWidth}px`,
    height: `${layout.outerHeight}px`,
    padding: `${bt}px ${br}px ${bb}px ${bl}px`,
    borderRadius: formatRadii(layout.outerRadii),
    '--tp-aspect': String(aspect),
    '--tp-screen-radius': formatRadii(layout.innerRadii),
    '--tp-bezel-top': `${bt}px`,
    '--tp-bezel-right': `${br}px`,
    '--tp-bezel-bottom': `${bb}px`,
    '--tp-bezel-left': `${bl}px`,
  } as React.CSSProperties;

  const isFold = geometry.formFactor.startsWith('fold-');
  const scalePercent = Math.round(scale * 100);

  return (
    <div
      className="tp-phone"
      data-landscape={geometry.landscape ? 'true' : undefined}
      data-shape={shape}
      data-form={geometry.formFactor}
      data-finish={geometry.finish}
      data-squircle={geometry.squircle ? 'true' : undefined}
      data-fold={isFold ? 'true' : undefined}
      data-resizing={resizing ? 'true' : undefined}
      style={frameStyle}
    >
      {geometry.buttons.map((btn, index) => (
        <span
          key={`${btn.side}-${btn.kind}-${index}`}
          className="tp-hw-btn"
          data-side={btn.side}
          data-kind={btn.kind}
          style={buttonStyle(btn)}
          aria-hidden="true"
        />
      ))}
      {renderHingeMarks(geometry.hinge)}
      {geometry.classicEarpieceEdge && (
        <span
          className="tp-hw-earpiece"
          data-edge={geometry.classicEarpieceEdge}
          aria-hidden="true"
        />
      )}
      {geometry.classicHomeEdge && (
        <span
          className="tp-hw-home-ring"
          data-edge={geometry.classicHomeEdge}
          aria-hidden="true"
        />
      )}
      {children}
      {resizable &&
        RESIZE_HANDLES.map((handle) => (
          <div
            key={handle.id}
            className="tp-resize-handle"
            data-handle={handle.id}
            data-active={activeHandle === handle.id ? 'true' : undefined}
            title="拖动缩放画面，双击还原默认大小"
            aria-label="拖动缩放手机画面"
            onPointerDown={(e) => onHandleDown(handle, e)}
            onPointerMove={onHandleMove}
            onPointerUp={finishDrag}
            onPointerCancel={finishDrag}
            onLostPointerCapture={finishDrag}
            onDoubleClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              onResetScale?.();
            }}
          />
        ))}
      {resizable && resizing && (
        <div className="tp-resize-readout" aria-live="polite">
          {scalePercent === 100 ? '适应窗口' : `${scalePercent}%`}
        </div>
      )}
    </div>
  );
}
