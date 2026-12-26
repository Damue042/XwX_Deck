import { registerEditionBridge } from './edition/bridge';
import { setupWebsitesFor } from '../../src/shared/setupWebsites';
import { appendRuntimeError } from '../../src/shared/errors';

declare const __NATIVE_ARCH__: 'arm64' | 'x64';
const native = (window as any).__TAURI__;
if (!native?.core?.invoke) throw new Error('Rust pilot requires its native Tauri host.');
const platform = navigator.platform.startsWith('Mac') ? 'darwin' : navigator.platform.startsWith('Win') ? 'win32' : 'linux';
document.documentElement.dataset.platform = platform;
let windowState = { nativeFrame: platform === 'darwin', maximized: false, fullscreen: false };
document.documentElement.dataset.nativeFrame = String(windowState.nativeFrame);
const subscriptions = new Map<string, Set<(value: any) => void>>();
const publish = (name: string, value: any) => subscriptions.get(name)?.forEach(listener => listener(value));
const subscribe = (name: string, listener: (value: any) => void) => {
  const listeners = subscriptions.get(name) ?? new Set();
  subscriptions.set(name, listeners);
  listeners.add(listener);
  return () => listeners.delete(listener);
};
const rpc = async (method: string, args: any[] = []) => {
  const value = await native.core.invoke('pilot_rpc', { method, args });
  if (value?.readiness) publish('state', value);
  if (value && typeof value.fullscreen === 'boolean') publish('window', { ...windowState, ...value });
  return value;
};
const methods = [
  'previewConfigurationImport', 'importConfigurations', 'chooseConfigurationImportFile',
  'getModelClients', 'addModelClient', 'removeModelClient', 'detectClientInstallations',
  'inspectClientInstallation',
  'getClientRoute', 'setClientRoute',
  'getOfficialChatgptAccount', 'checkOfficialQuotaReminder', 'dismissOfficialQuotaReminder', 'getOfficialChatgptResetCredits', 'consumeOfficialChatgptResetCredit', 'setSubscriptionRouting', 'refreshSubscriptionUsage', 'getSubscriptionAccounts', 'beginSubscriptionSignIn', 'reopenSubscriptionSignInBrowser', 'copySubscriptionSignInUrl', 'chooseOfficialCodexLocation', 'setOfficialCodexLocation', 'cancelSubscriptionSignIn', 'connectSubscriptionAccount', 'renameSubscriptionAccount', 'signOutSubscriptionAccount', 'openSubscriptionUsage',
  'getDiagnosticPreview', 'saveDiagnosticBundle', 'recordFrontendDiagnostic',
  'getState', 'getTraceStats', 'getUpdateState', 'getClaudeModels', 'getClaudeDesktopSync',
  'getCodexConfig', 'getCodexEnhancements', 'getCompatibleServiceConfig', 'getModelServices',
  'getServiceSwitching', 'setServiceSwitching', 'updateProviderClientModel', 'getProviders', 'saveProvider', 'deleteProvider', 'getConfigurationRemovalImpact', 'removeSubscriptionAccounts', 'switchClientProvider', 'fetchProviderModels',
  'fetchModels', 'validateProvider', 'getClaudeEnvironmentOverrides', 'isChatGptRunning',
  'setTheme', 'setLanguage', 'setAutomaticUpdates', 'setTraceAppearance', 'setTraceStoragePolicy', 'toggleTracing', 'toggleClient',
  'updateCodexConfig', 'setModelService', 'refresh', 'disableBreaksCodex',
  'minimizeWindow', 'toggleFullscreen', 'toggleMaximize', 'closeWindow', 'confirmApplicationExit', 'acknowledgeApplicationResetResult',
  'moveWindowStart', 'resizeWindowStart',
  'openSetupWebsite', 'openClientImport', 'checkForUpdates', 'downloadUpdate', 'restartAndInstall', 'cancelUpdate', 'confirmUpdateStartup',
  'setStartupEnabled', 'chooseTraceBackground', 'clearTraceBackground', 'repairApplication', 'migrateWebCryptoKey',
  'repairUnreadableSettings', 'repairInvalidCodexConfiguration', 'repairClientProviderSwitch', 'getBackupHistory', 'openBackupFolder', 'restoreBackup',
  'resetApplication', 'getApplicationResetResult', 'updateCodexEnhancements', 'updateClaudeModels', 'updateClaudeDesktopSync',
  'clearClaudeEnvironmentOverrides', 'updateCompatibleServiceConfig', 'chooseDirectory',
  'updateTraceDirectories', 'openDashboard', 'openDataFolder', 'openLogFolder', 'clearHistory',
  'inspectTraceIndexRepair', 'applyTraceIndexRepair', 'copyText', 'inspectStorageMigration', 'migrateStorage'
];
const bridge: any = Object.fromEntries(methods.map(method => [method, (...args: any[]) => rpc(method, args)]));
bridge.toggleGatewayClient = (id: string) => rpc("toggleClient", [id]);
bridge.setupWebsites = setupWebsitesFor(platform, __NATIVE_ARCH__);
bridge.onState = (listener: any) => subscribe('state', listener);
bridge.onStorageMigrationProgress = (listener: any) => subscribe('storageMigrationProgress', listener);
native.event.listen('xwxdeck-storage-migration-progress', (event: any) => publish('storageMigrationProgress', event.payload));
bridge.onWindowState = (listener: any) => { listener(windowState); return subscribe('window', listener); };
bridge.onUpdateState = (listener: any) => subscribe('update', listener);
bridge.onShowUpdateDetails = (listener: any) => subscribe('showUpdate', listener);
bridge.getPathForFile = () => ''; // Tauri supplies real paths through its native drag-drop event.
bridge.onNotice = (listener: any) => subscribe('notice', listener);
bridge.onClientRouteDisabled = (listener: any) => subscribe('clientRouteDisabled', listener);
bridge.onOfficialQuotaReminder = (listener: any) => subscribe('officialQuotaReminder', listener);
bridge.onOfficialQuotaReminderClear = (listener: any) => subscribe('officialQuotaReminderClear', listener);
bridge.onOfficialQuotaReminderResolved = (listener: any) => subscribe('officialQuotaReminderResolved', listener);
registerEditionBridge({bridge,rpc,native,subscribe,publish});
(window as any).xwxDeck = bridge;
native.event.listen('pilot-metadata', () => window.dispatchEvent(new CustomEvent('xwxdeck:metadata-changed')));
native.event.listen('pilot-exit-requested', () => window.dispatchEvent(new Event('xwxdeck:request-exit')));
native.event.listen('pilot-trace-action', (event: any) => {
  if (typeof event.payload === 'boolean') window.dispatchEvent(new CustomEvent('xwxdeck:trace-action', { detail: event.payload }));
});
native.event.listen('pilot-notice', (event: any) => publish('notice', event.payload));
native.event.listen('pilot-client-route-disabled', (event: any) => publish('clientRouteDisabled', event.payload));
native.event.listen('pilot-official-quota-reminder', (event: any) => publish('officialQuotaReminder', event.payload));
native.event.listen('pilot-official-quota-reminder-clear', () => publish('officialQuotaReminderClear', undefined));
native.event.listen('pilot-official-quota-reminder-resolved', (event: any) => publish('officialQuotaReminderResolved', event.payload));
native.event.listen('pilot-official-quota-reminder-open-models', () => window.dispatchEvent(new CustomEvent('xwxdeck:select-model-client', { detail: 'codex' })));
native.event.listen('pilot-state', (event: any) => publish('state', event.payload));
native.event.listen('pilot-update', (event: any) => publish('update', event.payload));
native.event.listen('pilot-window', (event: any) => { windowState = event.payload; publish('window', windowState); });
void rpc('getWindowState').then(value => { windowState = value; publish('window', value); });

// Native WebKit smoke is injected only when the host is launched with --smoke.
// Capture actual runtime errors; never substitute previewApi or mock backend data.
const errors: string[] = [];
window.addEventListener('error', event => appendRuntimeError(errors, event.message));
window.addEventListener('unhandledrejection', event => appendRuntimeError(errors, event.reason));
(window as any).__pilotErrors = errors;
