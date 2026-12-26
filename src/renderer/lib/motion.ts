import * as React from 'react';

export const MOTION_EASE = 'cubic-bezier(.32, .72, 0, 1)';
export const MOTION_EASE_ENTER = 'cubic-bezier(.16, 1, .3, 1)';
export const MOTION_EASE_EXIT = 'cubic-bezier(.4, 0, 1, 1)';
export const MOTION_EASE_MOVE = 'cubic-bezier(.22, 1, .36, 1)';

export const MOTION_DUR = {
  micro: 120,
  exit: 95,
  state: 180,
  panel: 220,
  reduced: 150,
} as const;

export interface RectSnapshot {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

const activeAnimations = new WeakMap<HTMLElement, Animation>();

export function prefersReducedMotion(): boolean {
  return typeof window !== 'undefined'
    && typeof window.matchMedia === 'function'
    && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

export function captureRect(el: Element | null | undefined): RectSnapshot | null {
  if (!el || typeof el.getBoundingClientRect !== 'function') return null;
  const r = el.getBoundingClientRect();
  if (r.width <= 0 || r.height <= 0) return null;
  return { left: r.left, top: r.top, width: r.width, height: r.height };
}

function trackAnimation(el: HTMLElement, anim: Animation): Animation {
  activeAnimations.get(el)?.cancel();
  activeAnimations.set(el, anim);
  const cleanup = () => {
    if (activeAnimations.get(el) === anim) activeAnimations.delete(el);
  };
  anim.addEventListener?.('finish', cleanup, { once: true });
  anim.addEventListener?.('cancel', cleanup, { once: true });
  return anim;
}

/**
 * Pure-transform FLIP from a captured bounding rect to the element's current rect.
 * Uses GPU-only transform so layout never reflows during motion.
 */
export function animateFlipRect(
  el: HTMLElement | null | undefined,
  from: RectSnapshot | null | undefined,
  options?: {
    readonly duration?: number;
    readonly scale?: 'none' | 'uniform' | 'both';
    readonly elevateZ?: string;
    readonly origin?: string;
  },
): Animation | null {
  if (!el || !from || prefersReducedMotion() || typeof el.animate !== 'function') return null;
  const to = el.getBoundingClientRect();
  if (to.width <= 0 || to.height <= 0) return null;

  const dx = from.left - to.left;
  const dy = from.top - to.top;
  const scaleMode = options?.scale ?? 'none';
  let sx = 1;
  let sy = 1;
  if (scaleMode === 'both') {
    sx = from.width / to.width;
    sy = from.height / to.height;
  } else if (scaleMode === 'uniform') {
    const ratio = from.height / to.height;
    if (ratio >= 0.45 && ratio <= 2.2) {
      sx = ratio;
      sy = ratio;
    }
  }
  if (Math.abs(dx) < 0.5 && Math.abs(dy) < 0.5 && Math.abs(sx - 1) < 0.01 && Math.abs(sy - 1) < 0.01) {
    return null;
  }

  const prevOrigin = el.style.transformOrigin;
  const prevZ = el.style.zIndex;
  el.style.transformOrigin = options?.origin ?? 'top left';
  if (options?.elevateZ) el.style.zIndex = options.elevateZ;

  const fromTransform = sx === 1 && sy === 1
    ? `translate3d(${dx}px, ${dy}px, 0)`
    : `translate3d(${dx}px, ${dy}px, 0) scale(${sx}, ${sy})`;

  const anim = trackAnimation(
    el,
    el.animate(
      [
        { transform: fromTransform },
        { transform: 'translate3d(0, 0, 0) scale(1, 1)' },
      ],
      {
        duration: options?.duration ?? MOTION_DUR.panel,
        easing: MOTION_EASE,
      },
    ),
  );

  const restore = () => {
    if (activeAnimations.get(el) === undefined || activeAnimations.get(el) === anim) {
      el.style.transformOrigin = prevOrigin;
      if (options?.elevateZ) el.style.zIndex = prevZ;
    }
  };
  anim.addEventListener?.('finish', restore, { once: true });
  anim.addEventListener?.('cancel', restore, { once: true });
  return anim;
}

/**
 * Staged surface enter animation. Under prefers-reduced-motion, strips
 * displacement and plays a brief opacity-only fade (~150ms).
 */
export function animateSurfaceEnter(
  el: HTMLElement | null | undefined,
  options?: {
    readonly x?: number;
    readonly y?: number;
    readonly scale?: number;
    readonly delay?: number;
    readonly duration?: number;
  },
): Animation | null {
  if (!el || typeof el.animate !== 'function') return null;
  if (prefersReducedMotion()) {
    return trackAnimation(
      el,
      el.animate(
        [{ opacity: 0 }, { opacity: 1 }],
        { duration: MOTION_DUR.reduced, easing: 'ease-out', fill: 'backwards' },
      ),
    );
  }
  const x = options?.x ?? 0;
  const y = options?.y ?? 0;
  const s = options?.scale ?? 1;
  const startTransform = s === 1
    ? `translate3d(${x}px, ${y}px, 0)`
    : `translate3d(${x}px, ${y}px, 0) scale(${s})`;
  return trackAnimation(
    el,
    el.animate(
      [
        { opacity: 0, transform: startTransform },
        { opacity: 1, transform: 'none' },
      ],
      {
        duration: options?.duration ?? MOTION_DUR.state,
        delay: options?.delay ?? 0,
        easing: MOTION_EASE_ENTER,
        fill: 'backwards',
      },
    ),
  );
}

interface LocalBox {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

function measureLocalBox(container: HTMLElement, target: HTMLElement): LocalBox | null {
  const c = container.getBoundingClientRect();
  const t = target.getBoundingClientRect();
  if (c.width <= 0 || c.height <= 0 || t.width <= 0 || t.height <= 0) return null;
  const left = t.left - c.left - container.clientLeft + container.scrollLeft;
  const top = t.top - c.top - container.clientTop + container.scrollTop;
  return { left, top, width: t.width, height: t.height };
}

/**
 * Shared GPU-only FLIP sliding capsule indicator for tabs, segmented controls,
 * and navigation rails. Resizes and hidden->visible transitions snap silently
 * so window resizes never trigger spurious animations.
 */
export function useSlidingIndicator(
  containerRef: React.RefObject<HTMLElement | null>,
  indicatorRef: React.RefObject<HTMLElement | null>,
  activeSelector: string,
  activeKey: string | number | null | undefined,
  options?: {
    readonly axis?: 'x' | 'y' | 'both';
    readonly duration?: number;
    readonly deps?: readonly unknown[];
  },
): void {
  const axis = options?.axis ?? 'x';
  const duration = options?.duration ?? MOTION_DUR.state;
  const extraDeps = options?.deps ?? [];
  const lastKeyRef = React.useRef<string | number | null | undefined>(undefined);
  const lastBoxRef = React.useRef<LocalBox | null>(null);
  const animRef = React.useRef<Animation | null>(null);

  const place = React.useCallback((animate: boolean) => {
    const container = containerRef.current;
    const indicator = indicatorRef.current;
    if (!container || !indicator) return;
    const active = container.querySelector<HTMLElement>(activeSelector);
    const next = active ? measureLocalBox(container, active) : null;
    if (!next) {
      indicator.style.opacity = '0';
      delete indicator.dataset.ready;
      lastBoxRef.current = null;
      return;
    }

    let fromBox = lastBoxRef.current;
    if (animate && animRef.current && animRef.current.playState === 'running') {
      const live = measureLocalBox(container, indicator);
      if (live) fromBox = live;
    }
    animRef.current?.cancel();
    animRef.current = null;

    indicator.style.left = `${next.left}px`;
    indicator.style.top = `${next.top}px`;
    indicator.style.width = `${next.width}px`;
    indicator.style.height = `${next.height}px`;
    indicator.style.opacity = '1';
    indicator.dataset.ready = 'true';

    if (animate && fromBox && !prefersReducedMotion() && typeof indicator.animate === 'function') {
      const dx = fromBox.left - next.left;
      const dy = fromBox.top - next.top;
      const sx = next.width > 0 ? fromBox.width / next.width : 1;
      const sy = next.height > 0 ? fromBox.height / next.height : 1;
      const moved = (axis !== 'y' && (Math.abs(dx) > 0.5 || Math.abs(sx - 1) > 0.01))
        || (axis !== 'x' && (Math.abs(dy) > 0.5 || Math.abs(sy - 1) > 0.01));
      if (moved) {
        indicator.style.transformOrigin = 'top left';
        const tx = axis === 'y' ? 0 : dx;
        const ty = axis === 'x' ? 0 : dy;
        const scaleX = axis === 'y' ? 1 : sx;
        const scaleY = axis === 'x' ? 1 : sy;
        animRef.current = indicator.animate(
          [
            { transform: `translate3d(${tx}px, ${ty}px, 0) scale(${scaleX}, ${scaleY})` },
            { transform: 'translate3d(0, 0, 0) scale(1, 1)' },
          ],
          { duration, easing: MOTION_EASE },
        );
      }
    }

    lastBoxRef.current = next;
  }, [activeSelector, axis, containerRef, duration, indicatorRef]);

  React.useLayoutEffect(() => {
    const keyChanged = lastKeyRef.current !== undefined && lastKeyRef.current !== activeKey;
    lastKeyRef.current = activeKey;
    place(keyChanged);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeKey, place, ...extraDeps]);

  React.useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    let frame = 0;
    const syncInstant = () => {
      if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame);
      if (typeof requestAnimationFrame === 'function') frame = requestAnimationFrame(() => place(false));
      else place(false);
    };
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(syncInstant) : null;
    ro?.observe(container);
    void document.fonts?.ready.then(syncInstant);
    return () => {
      if (typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frame);
      ro?.disconnect();
    };
  }, [containerRef, place]);
}

export function collectFollowingSiblings(anchor: HTMLElement | null | undefined): HTMLElement[] {
  const out: HTMLElement[] = [];
  let cur = anchor?.nextElementSibling ?? null;
  while (cur) {
    if (cur instanceof HTMLElement && !cur.hidden && cur.dataset.motionGhost !== 'true') {
      out.push(cur);
    }
    cur = cur.nextElementSibling;
  }
  return out;
}

interface DisclosureSnapshot {
  readonly siblingTops: ReadonlyArray<readonly [HTMLElement, number]>;
  readonly ghostNode: HTMLElement | null;
  readonly ghostHost: HTMLElement | null;
  readonly ghostStartClip: string;
  readonly ghostEndClip: string;
  readonly ghostStartOpacity: number;
}

function copyControlState(source: HTMLElement, clone: HTMLElement): void {
  const srcInputs = source.querySelectorAll<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>('input, textarea, select');
  const dstInputs = clone.querySelectorAll<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>('input, textarea, select');
  for (let i = 0; i < srcInputs.length && i < dstInputs.length; i++) {
    const src = srcInputs[i];
    const dst = dstInputs[i];
    if (src instanceof HTMLInputElement && dst instanceof HTMLInputElement) {
      dst.checked = src.checked;
      dst.value = src.value;
    } else {
      dst.value = src.value;
    }
  }
}

function resolveClipInsets(radius: string): { readonly collapsed: string; readonly expanded: string } {
  const hasRadius = radius !== '' && radius !== '0px' && radius !== '0px 0px 0px 0px';
  if (hasRadius) {
    return {
      collapsed: `inset(0 0 100% 0 round ${radius})`,
      expanded: `inset(0 0 0% 0 round ${radius})`,
    };
  }
  return {
    collapsed: 'inset(0 -16px 100% -16px)',
    expanded: 'inset(0 -16px 0% -16px)',
  };
}

/**
 * Pure GPU disclosure motion for inline collapsible panels (settings drawers,
 * accordion sections, inline forms). Never animates height or max-height:
 * layout updates once immediately, following siblings glide via FLIP translate3d,
 * and the panel unveils/folds via compositor clip-path + opacity.
 */
export function useDisclosureMotion(
  panelRef: React.RefObject<HTMLElement | null>,
  open: boolean,
  options?: {
    readonly getSiblings?: (panel: HTMLElement) => HTMLElement[];
    readonly duration?: number;
  },
): () => void {
  const duration = options?.duration ?? MOTION_DUR.panel;
  const getSiblingsRef = React.useRef(options?.getSiblings);
  getSiblingsRef.current = options?.getSiblings;

  const openRef = React.useRef(open);
  openRef.current = open;
  const prevOpenRef = React.useRef(open);
  const snapshotRef = React.useRef<DisclosureSnapshot | null>(null);
  const cleanupGhostRef = React.useRef<(() => void) | null>(null);

  const clearGhost = React.useCallback(() => {
    const fn = cleanupGhostRef.current;
    cleanupGhostRef.current = null;
    fn?.();
  }, []);

  React.useEffect(() => clearGhost, [clearGhost]);

  const prepare = React.useCallback(() => {
    const panel = panelRef.current;
    if (!panel || typeof panel.getBoundingClientRect !== 'function') return;

    clearGhost();

    const siblings = getSiblingsRef.current
      ? getSiblingsRef.current(panel)
      : collectFollowingSiblings(panel);
    const siblingTops: Array<readonly [HTMLElement, number]> = [];
    for (const el of siblings) {
      const r = el.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) siblingTops.push([el, r.top]);
    }

    let ghostNode: HTMLElement | null = null;
    let ghostHost: HTMLElement | null = null;
    let ghostStartClip = 'inset(0 -16px 0% -16px)';
    let ghostEndClip = 'inset(0 -16px 100% -16px)';
    let ghostStartOpacity = 1;

    if (openRef.current && !prefersReducedMotion() && typeof panel.animate === 'function') {
      const panelRect = panel.getBoundingClientRect();
      const host = panel.parentElement;
      if (host && panelRect.width > 0 && panelRect.height > 0) {
        const computed = getComputedStyle(panel);
        const radius = computed.borderRadius || '0px';
        const clips = resolveClipInsets(radius);
        const liveClip = computed.clipPath;
        const liveOpacity = Number.parseFloat(computed.opacity);
        ghostStartClip = liveClip && liveClip.startsWith('inset(') ? liveClip : clips.expanded;
        ghostEndClip = clips.collapsed;
        ghostStartOpacity = Number.isFinite(liveOpacity) ? liveOpacity : 1;

        const hostRect = host.getBoundingClientRect();
        const top = panelRect.top - hostRect.top + host.scrollTop - host.clientTop;
        const left = panelRect.left - hostRect.left + host.scrollLeft - host.clientLeft;

        activeAnimations.get(panel)?.cancel();
        const clone = panel.cloneNode(true) as HTMLElement;
        copyControlState(panel, clone);
        clone.removeAttribute('id');
        clone.removeAttribute('hidden');
        clone.querySelectorAll('[id]').forEach(el => el.removeAttribute('id'));
        clone.setAttribute('aria-hidden', 'true');
        clone.dataset.motionGhost = 'true';
        clone.inert = true;
        clone.style.display = computed.display === 'none' ? 'block' : computed.display;
        clone.style.position = 'absolute';
        clone.style.top = `${top}px`;
        clone.style.left = `${left}px`;
        clone.style.width = `${panelRect.width}px`;
        clone.style.height = `${panelRect.height}px`;
        clone.style.margin = '0';
        clone.style.boxSizing = 'border-box';
        clone.style.pointerEvents = 'none';
        clone.style.zIndex = '0';

        ghostNode = clone;
        ghostHost = host;
      }
    }

    for (const [el] of siblingTops) {
      activeAnimations.get(el)?.cancel();
    }
    activeAnimations.get(panel)?.cancel();

    snapshotRef.current = {
      siblingTops,
      ghostNode,
      ghostHost,
      ghostStartClip,
      ghostEndClip,
      ghostStartOpacity,
    };
  }, [clearGhost, panelRef]);

  React.useLayoutEffect(() => {
    if (prevOpenRef.current === open) return;
    prevOpenRef.current = open;

    const panel = panelRef.current;
    const snap = snapshotRef.current;
    snapshotRef.current = null;
    clearGhost();

    if (!panel || typeof panel.animate !== 'function') return;

    if (open) {
      if (prefersReducedMotion()) {
        animateSurfaceEnter(panel);
        return;
      }
      if (snap) {
        for (const [el, beforeTop] of snap.siblingTops) {
          const r = el.getBoundingClientRect();
          if (r.width <= 0 || r.height <= 0) continue;
          const dy = beforeTop - r.top;
          if (Math.abs(dy) > 0.5) {
            trackAnimation(
              el,
              el.animate(
                [{ transform: `translate3d(0, ${dy}px, 0)` }, { transform: 'translate3d(0, 0, 0)' }],
                { duration, easing: MOTION_EASE },
              ),
            );
          }
        }
      }
      const panelRect = panel.getBoundingClientRect();
      if (panelRect.width > 0 && panelRect.height > 0) {
        const radius = getComputedStyle(panel).borderRadius || '0px';
        const clips = resolveClipInsets(radius);
        trackAnimation(
          panel,
          panel.animate(
            [
              { opacity: 0.25, clipPath: clips.collapsed },
              { opacity: 1, clipPath: clips.expanded },
            ],
            { duration, easing: MOTION_EASE },
          ),
        );
      }
      return;
    }

    if (prefersReducedMotion() || !snap) return;
    const closeDuration = Math.min(duration, 200);
    for (const [el, beforeTop] of snap.siblingTops) {
      const r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) continue;
      const dy = beforeTop - r.top;
      if (Math.abs(dy) > 0.5) {
        trackAnimation(
          el,
          el.animate(
            [{ transform: `translate3d(0, ${dy}px, 0)` }, { transform: 'translate3d(0, 0, 0)' }],
            { duration: closeDuration, easing: MOTION_EASE },
          ),
        );
      }
    }

    if (snap.ghostNode && snap.ghostHost) {
      const host = snap.ghostHost;
      const ghost = snap.ghostNode;
      const hostWasStatic = getComputedStyle(host).position === 'static';
      const prevInlinePos = host.style.position;
      if (hostWasStatic) host.style.position = 'relative';
      host.appendChild(ghost);
      const anim = ghost.animate(
        [
          { opacity: snap.ghostStartOpacity, clipPath: snap.ghostStartClip },
          { opacity: 0, clipPath: snap.ghostEndClip },
        ],
        { duration: closeDuration, easing: MOTION_EASE, fill: 'forwards' },
      );
      let cleaned = false;
      const cleanup = () => {
        if (cleaned) return;
        cleaned = true;
        anim.cancel();
        ghost.remove();
        if (hostWasStatic && !host.querySelector(':scope > [data-motion-ghost="true"]')) {
          host.style.position = prevInlinePos;
        }
        if (cleanupGhostRef.current === cleanup) cleanupGhostRef.current = null;
      };
      cleanupGhostRef.current = cleanup;
      anim.addEventListener?.('finish', cleanup, { once: true });
      anim.addEventListener?.('cancel', cleanup, { once: true });
    }
  }, [clearGhost, duration, open, panelRef]);

  return prepare;
}

/**
 * Keeps a fixed list ranked while its panel is hidden, and freezes that
 * order once the panel is active.
 *
 * Detection and account reads arrive after the panel is already on screen.
 * If the order followed those reads, icons would move while the user is
 * looking at them. Ranking during the hidden period means the first paint
 * after activation is already correct, not re-sorted. A fresh visit ranks
 * again with the data collected while the panel was hidden. Layout effects
 * run before paint, so a first activation never shows a half-applied order.
 */
export function useStableOrder<T extends string>(
  ids: readonly T[],
  rank: (id: T) => number,
  active: boolean,
): readonly T[] {
  const [order, setOrder] = React.useState<readonly T[]>(ids);
  const frozen = React.useRef(false);
  React.useLayoutEffect(() => {
    if (active && frozen.current) return;
    frozen.current = active;
    const next = [...ids].sort((a, b) => rank(a) - rank(b));
    setOrder(current => current.length === next.length && current.every((id, index) => id === next[index]) ? current : next);
  });
  return order;
}
