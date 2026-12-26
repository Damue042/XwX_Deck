import * as React from 'react';

/** Keep the page position independently for every selected client or profile. */
export function usePageScroll(ref: React.RefObject<HTMLElement | null>, key: string, active: boolean): void {
  const positions = React.useRef(new Map<string, number>());
  React.useLayoutEffect(() => {
    const element = ref.current;
    if (!active || !element) return;
    element.scrollTop = positions.current.get(key) ?? 0;
    const remember = () => positions.current.set(key, element.scrollTop);
    element.addEventListener('scroll', remember);
    return () => element.removeEventListener('scroll', remember);
  }, [ref, key, active]);
}

export interface ScrollFadeOptions {
  readonly axis?: 'y' | 'x';
  readonly startSize?: number;
  readonly endSize?: number;
  readonly deps?: readonly unknown[];
}

function attachScrollFade(element: HTMLElement, axis: 'y' | 'x', startSize: number, endSize: number): () => void {
  let frame = 0;
  let lastStart: boolean | null = null;
  let lastEnd: boolean | null = null;
  const update = () => {
    frame = 0;
    const pos = axis === 'x' ? element.scrollLeft : element.scrollTop;
    const max = axis === 'x'
      ? element.scrollWidth - element.clientWidth
      : element.scrollHeight - element.clientHeight;
    const hasStart = pos > 2;
    const hasEnd = max - pos > 2;
    if (hasStart !== lastStart) {
      lastStart = hasStart;
      element.style.setProperty('--scroll-fade-start', hasStart ? `${startSize}px` : '0px');
    }
    if (hasEnd !== lastEnd) {
      lastEnd = hasEnd;
      element.style.setProperty('--scroll-fade-end', hasEnd ? `${endSize}px` : '0px');
    }
  };
  const schedule = () => {
    if (frame) return;
    if (typeof requestAnimationFrame === 'function') frame = requestAnimationFrame(update);
    else update();
  };

  element.dataset.scrollFade = axis;
  update();
  element.addEventListener('scroll', schedule, { passive: true });
  const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(schedule) : null;
  ro?.observe(element);
  const mo = typeof MutationObserver !== 'undefined' ? new MutationObserver(schedule) : null;
  mo?.observe(element, { childList: true, subtree: true });

  return () => {
    if (frame && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame);
    element.removeEventListener('scroll', schedule);
    ro?.disconnect();
    mo?.disconnect();
    delete element.dataset.scrollFade;
    element.style.removeProperty('--scroll-fade-start');
    element.style.removeProperty('--scroll-fade-end');
  };
}

/**
 * Updates `--scroll-fade-start` and `--scroll-fade-end` on a ref-owned scrollable
 * container so hidden-scrollbar edges fade softly only where overflow exists.
 */
export function useScrollFade(
  ref: React.RefObject<HTMLElement | null>,
  options?: ScrollFadeOptions,
): void {
  const axis = options?.axis ?? 'y';
  const startSize = options?.startSize ?? 20;
  const endSize = options?.endSize ?? 24;
  const extraDeps = options?.deps ?? [];
  React.useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return undefined;
    return attachScrollFade(element, axis, startSize, endSize);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ref, axis, startSize, endSize, ...extraDeps]);
}

/** Callback-ref variant for conditionally mounted scrollable containers. */
export function useScrollFadeRef(
  axis: 'y' | 'x' = 'y',
  startSize = 20,
  endSize = 24,
): (node: HTMLElement | null) => void {
  const cleanupRef = React.useRef<(() => void) | null>(null);
  React.useEffect(() => () => {
    cleanupRef.current?.();
    cleanupRef.current = null;
  }, []);
  return React.useCallback((node: HTMLElement | null) => {
    cleanupRef.current?.();
    cleanupRef.current = node ? attachScrollFade(node, axis, startSize, endSize) : null;
  }, [axis, startSize, endSize]);
}
