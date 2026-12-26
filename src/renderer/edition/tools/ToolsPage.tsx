import * as React from 'react';
import { isDesktop } from '@/bridge/api';
import { animateFlipRect, animateSurfaceEnter, captureRect, type RectSnapshot } from '@/lib/motion';
import { showToast } from '@/lib/toast';
import { DeviceConsole } from './DeviceConsole';
import { DocExportTool, type DocExportBusyStatus } from './DocExportTool';
import { FEISHU_PASTE_EVENT, isFeishuSourceText, type FeishuPastePayload } from './FeishuExportTool';
import { HeroSmsTool } from './HeroSmsTool';

interface PendingFeishuWindow extends Window {
  __xwxPendingFeishuPaste?: FeishuPastePayload;
}

function isEditableElement(node: EventTarget | null): boolean {
  if (!(node instanceof Element)) return false;
  const tag = node.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true;
  if ((node as HTMLElement).isContentEditable) return true;
  return Boolean(node.closest('input, textarea, select, [contenteditable="true"], [contenteditable=""]'));
}

interface Props {
  readonly active: boolean;
}

const PREVIEW_FEISHU_SCENARIOS = new Set([
  'normal',
  'auth-fail',
  'model-error',
  'partial-warn',
]);

export function ToolsPage({ active }: Props): React.ReactElement {
  const initialSmsPreview = React.useMemo(() => {
    if (isDesktop()) return false;
    return new URLSearchParams(window.location.search).has('sms');
  }, []);
  const initialFeishuPreview = React.useMemo(() => {
    if (isDesktop()) return false;
    const params = new URLSearchParams(window.location.search);
    const raw = (params.get('feishu') || '').trim();
    return params.has('feishu-lab') || PREVIEW_FEISHU_SCENARIOS.has(raw);
  }, []);

  const [tool, setToolState] = React.useState<'home' | 'excel' | 'device' | 'sms'>(() => (
    initialSmsPreview ? 'sms' : initialFeishuPreview ? 'excel' : 'home'
  ));
  const [docBusy, setDocBusy] = React.useState<DocExportBusyStatus>(null);

  const pageInnerRef = React.useRef<HTMLDivElement>(null);
  const lastToolRef = React.useRef<'excel' | 'device' | 'sms' | null>(null);
  const pendingTransitionRef = React.useRef<{
    direction: 'enter' | 'exit';
    tool: 'excel' | 'device' | 'sms';
    titleRect: RectSnapshot | null;
  } | null>(null);

  const setTool = React.useCallback((next: 'home' | 'excel' | 'device' | 'sms') => {
    setToolState(prev => {
      if (prev === next) return prev;
      const root = pageInnerRef.current;
      if (root) {
        if (prev === 'home' && next !== 'home') {
          lastToolRef.current = next;
          const card = root.querySelector<HTMLElement>(`.tp-card[data-tool="${next}"]`);
          const label = card?.querySelector<HTMLElement>('.tp-card-name');
          pendingTransitionRef.current = { direction: 'enter', tool: next, titleRect: captureRect(label) };
        } else if (prev !== 'home' && next === 'home') {
          lastToolRef.current = prev;
          const heading = root.querySelector<HTMLElement>(
            prev === 'excel'
              ? '#tool-panel-excel .tp-head h1'
              : prev === 'sms'
                ? '#tool-panel-sms .tp-head h1'
                : '.tp-root .tp-head h1, .tp-root .tp-head .tp-head-title, .tp-root .tp-switch span',
          );
          pendingTransitionRef.current = { direction: 'exit', tool: prev, titleRect: captureRect(heading) };
        }
      }
      return next;
    });
  }, []);

  React.useLayoutEffect(() => {
    const pending = pendingTransitionRef.current;
    const root = pageInnerRef.current;
    if (!pending || !root) return;
    pendingTransitionRef.current = null;
    if (pending.direction === 'enter' && tool !== 'home') {
      const panel = tool === 'excel'
        ? root.querySelector<HTMLElement>('#tool-panel-excel')
        : tool === 'sms'
          ? root.querySelector<HTMLElement>('#tool-panel-sms')
          : root.querySelector<HTMLElement>('.tp-root');
      const heading = panel?.querySelector<HTMLElement>('.tp-head h1, .tp-head .tp-head-title, .tp-switch span');
      animateFlipRect(heading, pending.titleRect, { duration: 220, scale: 'uniform' });
      const body = panel?.querySelector<HTMLElement>('.tp-choose, .tp-guide, .tp-device, .feishu-sheet, .tp-drop:not([hidden]), .excel-work[data-open="true"], .sms-workspace, .sms-setup');
      animateSurfaceEnter(body, { y: 8, delay: 45, duration: 180 });
      const activeEl = document.activeElement;
      if (!activeEl || activeEl === document.body || activeEl.classList.contains('tp-card')) {
        panel?.querySelector<HTMLButtonElement>('.tp-back')?.focus({ preventScroll: true });
      }
    } else if (pending.direction === 'exit' && tool === 'home') {
      const card = root.querySelector<HTMLElement>(`.tp-card[data-tool="${pending.tool}"]`);
      const label = card?.querySelector<HTMLElement>('.tp-card-name');
      animateFlipRect(label, pending.titleRect, { duration: 200, scale: 'uniform' });
      animateSurfaceEnter(root.querySelector<HTMLElement>('.tp-home'), { y: -4, duration: 160 });
      card?.focus({ preventScroll: true });
    }
  }, [tool]);

  React.useEffect(() => {
    if (!initialSmsPreview && !initialFeishuPreview) return;
    window.dispatchEvent(new CustomEvent('xwxdeck:navigate', { detail: 'tools' }));
  }, [initialSmsPreview, initialFeishuPreview]);

  React.useEffect(() => {
    const onBusy = (event: Event) => {
      const status = (event as CustomEvent<DocExportBusyStatus>).detail;
      setDocBusy(status === 'excel' || status === 'feishu' ? status : null);
    };
    window.addEventListener('xwxdeck:doc-export-busy', onBusy);
    return () => window.removeEventListener('xwxdeck:doc-export-busy', onBusy);
  }, []);

  React.useEffect(() => {
    if (!active) return undefined;
    const onPaste = (event: ClipboardEvent) => {
      if (event.defaultPrevented) return;
      if (isEditableElement(event.target) || isEditableElement(document.activeElement)) return;
      const plain = event.clipboardData?.getData('text/plain') || event.clipboardData?.getData('text') || '';
      if (!isFeishuSourceText(plain)) return;
      const html = event.clipboardData?.getData('text/html') || '';
      event.preventDefault();
      const payload: FeishuPastePayload = {
        id: Date.now() + Math.random(),
        text: plain,
        html: html || undefined,
        at: Date.now(),
      };
      (window as PendingFeishuWindow).__xwxPendingFeishuPaste = payload;
      setTool('excel');
      window.dispatchEvent(new CustomEvent<FeishuPastePayload>(FEISHU_PASTE_EVENT, { detail: payload }));
      showToast('已识别飞书链接', 'info', 'feishu-paste-detected');
    };
    window.addEventListener('paste', onPaste, true);
    return () => window.removeEventListener('paste', onPaste, true);
  }, [active, setTool]);

  return (
    <section
      className={`page${active ? ' current' : ''}`}
      id="page-tools"
      aria-label="工具"
      inert={active ? undefined : true}
    >
      <div ref={pageInnerRef} className="page-inner">
        <div hidden={tool === 'excel'} className={tool === 'home' ? 'tp-home' : undefined}>
          {tool === 'home' && <h1>工具</h1>}
          <div className={tool === 'home' ? 'tp-cards' : undefined}>
            {tool === 'home' && (
              <button type="button" className="tp-card" data-tool="excel" onClick={() => setTool('excel')}>
                <span className="tp-art" aria-hidden="true"><i className="sheet" /><i className="doc" /></span>
                <span className="tp-card-name">
                  文档转 Markdown
                  {docBusy === 'excel' ? <span>转换中</span> : docBusy === 'feishu' ? <span>导出中</span> : null}
                </span>
              </button>
            )}
            <div className={tool === 'home' ? 'tp-card-slot' : undefined} hidden={tool !== 'home' && tool !== 'device'}>
              <DeviceConsole active={active} expanded={tool === 'device'} setExpanded={open => setTool(open ? 'device' : 'home')} />
            </div>
            <div className={tool === 'home' ? 'tp-card-slot' : undefined} hidden={tool !== 'home' && tool !== 'sms'}>
              <HeroSmsTool active={active} expanded={tool === 'sms'} setExpanded={open => setTool(open ? 'sms' : 'home')} />
            </div>
          </div>
        </div>

        <div hidden={tool !== 'excel'}>
          <DocExportTool
            active={active}
            expanded={tool === 'excel'}
            setExpanded={open => setTool(open ? 'excel' : 'home')}
            allowDrop={tool === 'home' || tool === 'excel'}
            onBusyChange={setDocBusy}
          />
        </div>
      </div>
    </section>
  );
}
