import { StrictMode, Suspense, lazy } from "react";
import { createRoot } from "react-dom/client";
import "@/styles.css";
import { ErrorBoundary } from "@/components/ui/error-boundary";
import { initTheme } from "@/lib/theme";
import { getLanguage, loadLanguage } from "@/lib/i18n";
import "../shared/edit-context-menu.browser.js";

// A tray or recovery window does not need to parse and initialize the manager.
const App = lazy(() => import("./App.js").then(module => ({ default: module.App })));
const TrayMenu = lazy(() => import("./features/shell/TrayMenu.js").then(module => ({ default: module.TrayMenu })));
const StartupRecovery = lazy(() => import("./features/shell/StartupRecovery.js").then(module => ({ default: module.StartupRecovery })));
const EditionSurface = lazy(() =>
  import("./edition/surface.js").then(module => ({
    default: () => module.renderEditionSurface?.(document.documentElement.dataset.surface) ?? null,
  })),
);

initTheme();

// Capture uncaught renderer errors into the bounded local diagnostic ring.
if (typeof window !== 'undefined') {
  const seenGlobalErrors = new Set<string>();
  const recordUncaught = (event: string, message: string, detail: Record<string, unknown>) => {
    const signature = `${event}:${message}`.slice(0, 160);
    if (seenGlobalErrors.has(signature) || seenGlobalErrors.size >= 16) return;
    seenGlobalErrors.add(signature);
    const fn = window.xwxDeck?.recordFrontendDiagnostic;
    if (typeof fn === 'function') {
      void fn({ category: 'frontend', event, level: 'error', summary: message.slice(0, 300), detail }).catch(() => undefined);
    }
  };
  window.addEventListener('error', e => {
    const msg = e.message || (e.error instanceof Error ? e.error.message : 'Uncaught window error');
    const stack = e.error instanceof Error && e.error.stack ? e.error.stack.split('\n').slice(0, 6).join('\n') : undefined;
    recordUncaught('window_error', msg, {
      ...(e.filename ? { filename: e.filename } : {}),
      ...(e.lineno ? { lineno: e.lineno, colno: e.colno } : {}),
      ...(stack ? { stack } : {}),
    });
  });
  window.addEventListener('unhandledrejection', e => {
    const reason = e.reason;
    const msg = reason instanceof Error ? reason.message : typeof reason === 'string' ? reason : 'Unhandled promise rejection';
    const stack = reason instanceof Error && reason.stack ? reason.stack.split('\n').slice(0, 6).join('\n') : undefined;
    recordUncaught('unhandled_rejection', msg, stack ? { stack } : {});
  });
}

const container = document.getElementById("root");
if (!container) throw new Error("root container missing");
const surface = document.documentElement.dataset.surface;

async function boot(): Promise<void> {
  await loadLanguage(getLanguage()).catch(() => undefined);
  createRoot(container!).render(
    <StrictMode>
      <ErrorBoundary scope="app" moduleId="root">
        <Suspense fallback={<span className="sr-only">加载中…</span>}>
          {surface === 'tray'
            ? <TrayMenu />
            : surface === 'recovery'
              ? <StartupRecovery />
              : surface === 'device-float'
                ? <EditionSurface />
                : <App />}
        </Suspense>
      </ErrorBoundary>
    </StrictMode>,
  );
}

void boot();
