import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { build } from 'esbuild';
import { JSDOM } from 'jsdom';

const dom = new JSDOM('<div id="root"></div>', { url: 'https://fixture.invalid' });
for (const name of ['window', 'document', 'navigator', 'HTMLElement', 'HTMLInputElement', 'HTMLTextAreaElement', 'HTMLSelectElement', 'Element', 'Node', 'DocumentFragment', 'ShadowRoot', 'MutationObserver', 'Event', 'MouseEvent', 'CustomEvent', 'localStorage']) {
  Object.defineProperty(globalThis, name, { configurable: true, value: name === 'window' ? dom.window : dom.window[name] });
}
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
globalThis.getComputedStyle=dom.window.getComputedStyle.bind(dom.window);
globalThis.requestAnimationFrame=dom.window.requestAnimationFrame=fn=>setTimeout(()=>fn(performance.now()),0);
globalThis.cancelAnimationFrame=dom.window.cancelAnimationFrame=clearTimeout;
globalThis.ResizeObserver=dom.window.ResizeObserver=class{observe(){} unobserve(){} disconnect(){}};
globalThis.PointerEvent=dom.window.PointerEvent=dom.window.MouseEvent;
dom.window.matchMedia=()=>({matches:false,addEventListener(){},removeEventListener(){}});
dom.window.HTMLElement.prototype.scrollIntoView=()=>{};
const require = createRequire(import.meta.url);
const React = require('react'), { act } = React, { createRoot } = require('react-dom/client');
const checks = [], notices = [], calls = [], confirmations = [], writes = [];
const trayCalls = [];
window.__TAURI__ = {
  core: { async invoke(_command, input) { trayCalls.push(input); return { enabled: true, busy: true, theme: 'night', language: 'zh-CN' }; } },
  event: { async listen() { return () => {}; } }
};
let resolveStart, exitCount = 0, failStop = false;
const bridge = {
  booted: false, runtime: { tracingEnabled: false, clients: [], traceTransition: false },
  patch(value) { if (value.runtime) bridge.runtime = value.runtime; return true; },
  api: {
    async toggleTracing(enabled, force) {
      calls.push([enabled, force]);
      if (enabled) await new Promise(resolve => { resolveStart = resolve; });
      if (!enabled && failStop) throw Error('fixture: permission denied');
      return { ...bridge.runtime, tracingEnabled: enabled };
    },
    async getState() { return bridge.runtime; },
    async confirmApplicationExit() { exitCount++; },
  }
};
globalThis.__operationIntent = { bridge, notices, calls, confirmations, writes };
const compiled = await build({
  stdin: { contents: "export { TraceRecoveryActions } from './src/renderer/features/shell/TraceRecoveryActions'; export { NativeLifecycleActions } from './src/renderer/features/shell/NativeLifecycleActions'; export { TrayMenu } from './src/renderer/features/shell/TrayMenu'; export { SettingsPage } from './src/renderer/features/settings/SettingsPage';", resolveDir: resolve('.'), loader: 'tsx' },
  bundle: true, platform: 'node', format: 'cjs', write: false,
  alias: { '@': resolve('src/renderer') }, external: ['react', 'react/*'],
  plugins: [{ name: 'intent-fixture', setup(builder) {
    builder.onResolve({filter:/(?:^\.\/|^@\/features\/settings\/)(ProvidersPanel|RepairCenterSheet|BackupHistorySheet|LanguagePicker)$/},args=>({path:args.path.split('/').at(-1),namespace:'empty'}));
    builder.onLoad({filter:/.*/,namespace:'empty'},({path})=>({contents:`export const ${path}=()=>null;`}));
    builder.onResolve({filter:/^@\/bridge\/api$/},()=>({path:'api',namespace:'empty-api'}));
    builder.onLoad({filter:/.*/,namespace:'empty-api'},()=>({contents:'export const isDesktop=()=>false;'}));
    builder.onResolve({ filter: /^@\/(bridge\/store|lib\/i18n|lib\/theme|lib\/toast|components\/ui\/confirm-dialog)$/ }, args => ({ path: args.path, namespace: 'fixture' }));
    builder.onLoad({ filter: /.*/, namespace: 'fixture' }, ({ path }) => ({ contents:
      path.endsWith('store') ? 'export const useBridge=()=>globalThis.__operationIntent.bridge;' :
      path.endsWith('i18n') ? 'export const t=value=>value;export const useLanguage=()=>"zh-CN";export const applyLanguage=()=>{};export const isLanguage=()=>true;export const changeLanguage=async()=>{};' :
      path.endsWith('theme') ? 'export const applyTheme=()=>{};' :
      path.endsWith('confirm-dialog') ? 'export const useConfirm=()=>async input=>{globalThis.__operationIntent.confirmations.push(input);return false;};export const useConfirmChecked=()=>async input=>{globalThis.__operationIntent.confirmations.push(input);return {confirmed:true,checked:false};};' :
      `export const TRACE_ACTION_EVENT='intent-trace'; export const showLifecycleNotice=value=>globalThis.__operationIntent.notices.push(value); export const showToast=(...value)=>globalThis.__operationIntent.notices.push(value); export const showErrorToast=(...value)=>globalThis.__operationIntent.notices.push(value);export const openConfiguration=()=>{}; export const hasToast=()=>false;export const closeToast=()=>{};export const clearLifecycleNotice=()=>{};export const openBackups=()=>{};export const setLifecycleActionsBusy=()=>{};`
    }));
  } }]
});
const module = { exports: {} };
new Function('require', 'module', 'exports', compiled.outputFiles[0].text)(require, module, module.exports);
const root = createRoot(document.getElementById('root'));
const render = () => act(async () => root.render(React.createElement(React.Fragment, null,
  React.createElement(module.exports.TraceRecoveryActions), React.createElement(module.exports.NativeLifecycleActions))));
const trace = enabled => act(async () => window.dispatchEvent(new CustomEvent('intent-trace', { detail: enabled })));
async function settle() { await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)); }); }
const pass = label => { checks.push(label); console.log('PASS ' + label); };
try {
  await render();
  await trace(true); await trace(false);
  assert.deepEqual(calls, [[true, false]]);
  await act(async () => resolveStart()); await settle();
  assert.deepEqual(calls, [[true, false], [false, true]]);
  assert.equal(bridge.runtime.tracingEnabled, false);
  assert.equal(confirmations.length, 0);
  pass('queued Trace off intent runs after Trace on without confirmation and uses force stop');

  await trace(false); await trace(false);
  assert.deepEqual(calls.slice(-2), [[false, true], [false, true]]);
  assert.equal(confirmations.length, 0);
  pass('repeated stop from shared page, notice and tray event path executes directly');

  failStop = true;
  await trace(false); await settle();
  assert.equal(confirmations.length, 0);
  assert.ok(notices.some(value => value.type === 'error' && /权限|permission denied/.test(value.description)));
  assert.ok(!notices.some(value => JSON.stringify(value).includes('Gateway 继续运行')));
  pass('actual failure remains visible without asking for another takeover or claiming a running Gateway');

  bridge.runtime.tracingEnabled = true;
  await act(async () => window.dispatchEvent(new Event('xwxdeck:request-exit')));
  await act(async () => window.dispatchEvent(new Event('xwxdeck:request-exit')));
  assert.equal(exitCount, 2); assert.equal(confirmations.length, 0);
  pass('explicit exit reaches the native exit command directly even while Trace is active');
  await act(async () => root.render(React.createElement(module.exports.TrayMenu)));
  const items = document.querySelectorAll('[role="menuitem"]');
  assert.equal(items[0].disabled, false); assert.equal(items[1].disabled, false);
  await act(async () => items[1].click());
  await act(async () => items[0].click());
  assert.ok(trayCalls.some(value => value.action === 'exit'));
  assert.ok(trayCalls.some(value => value.action === 'trace' && value.enabled === false));
  assert.equal(confirmations.length, 0);
  pass('the actual busy tray keeps Exit and Trace commands available and submits their explicit targets');
  let releaseStats,refreshCount=0;
  const heldStats=new Promise(resolve=>{releaseStats=resolve;});
  const storageWrites=[];
  bridge.runtime={tracingEnabled:true,clients:[],traceUsageOnly:true,traceWarningGB:4,traceDetailLimitGB:4,traceAutoCleanup:true,traceStorageBytes:0,startup:{supported:false}};
  bridge.refreshStats=async()=>{refreshCount++;await heldStats;};
  bridge.api.setTraceStoragePolicy=async input=>{storageWrites.push(input);return {...bridge.runtime,traceUsageOnly:input.usageOnly};};
  await act(async()=>root.render(React.createElement(module.exports.SettingsPage,{active:true})));
  await act(async()=>document.querySelector('#traceUsageOnly').click());await settle();
  assert.deepEqual(storageWrites,[{usageOnly:false}]);assert.equal(refreshCount,1);
  assert.equal(document.querySelector('#traceUsageOnly').disabled,false);
  await act(async()=>document.querySelector('#traceUsageOnly').click());await settle();
  assert.deepEqual(storageWrites,[{usageOnly:false},{usageOnly:true}]);
  assert.equal(bridge.runtime.traceUsageOnly,true);assert.equal(refreshCount,2);
  await act(async()=>releaseStats());await settle();
  assert.equal(bridge.runtime.traceUsageOnly,true);
  pass('a pending statistics refresh cannot swallow the next visible usage-only switch intent or restore the previous choice');
  let releaseLimitStats;
  const heldLimitStats=new Promise(resolve=>{releaseLimitStats=resolve;});
  bridge.runtime={...bridge.runtime,traceUsageOnly:false};
  bridge.refreshStats=async()=>{await heldLimitStats;};
  bridge.api.setTraceStoragePolicy=async input=>{storageWrites.push(input);return {...bridge.runtime,...(input.usageOnly===undefined?{}:{traceUsageOnly:input.usageOnly}),...(input.limitGB===undefined?{}:{traceWarningGB:input.limitGB,traceDetailLimitGB:input.limitGB})};};
  await act(async()=>root.render(React.createElement(module.exports.SettingsPage,{active:true,key:'capacity'})));
  await act(async()=>document.querySelector('.trace-storage-limit').click());
  await act(async()=>{const input=document.querySelector('#traceWarningGB');Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype,'value').set.call(input,'8');input.dispatchEvent(new Event('input',{bubbles:true}));});
  await act(async()=>document.querySelector('#traceWarningGB').dispatchEvent(new dom.window.KeyboardEvent('keydown',{key:'Enter',bubbles:true})));await settle();
  assert.deepEqual(storageWrites.at(-1),{limitGB:8});
  await act(async()=>document.querySelector('#traceUsageOnly').click());await settle();
  assert.deepEqual(storageWrites.at(-1),{usageOnly:true});assert.equal(bridge.runtime.traceWarningGB,8);
  await act(async()=>releaseLimitStats());await settle();
  pass('a completed capacity write releases the shared operation lock before statistics refresh and accepts the next usage choice');
  let releaseZeroStats;
  const heldZeroStats=new Promise(resolve=>{releaseZeroStats=resolve;});
  bridge.runtime={...bridge.runtime,traceUsageOnly:false,traceWarningGB:8,traceDetailLimitGB:8};
  bridge.refreshStats=async()=>{await heldZeroStats;};
  await act(async()=>root.render(React.createElement(module.exports.SettingsPage,{active:true,key:'zero-usage-only'})));
  await act(async()=>document.querySelector('.trace-storage-limit').click());
  await act(async()=>{const input=document.querySelector('#traceWarningGB');Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype,'value').set.call(input,'0');input.dispatchEvent(new Event('input',{bubbles:true}));});
  assert.equal(document.querySelector('#traceWarningGB').getAttribute('aria-invalid'),'false');
  assert.equal(document.querySelector('#traceWarningGBFeedback'),null);
  await act(async()=>document.querySelector('#traceWarningGB').dispatchEvent(new dom.window.KeyboardEvent('keydown',{key:'Enter',bubbles:true})));await settle();
  assert.deepEqual(storageWrites.at(-1),{usageOnly:true});
  assert.equal(bridge.runtime.traceUsageOnly,true);
  assert.equal(bridge.runtime.traceWarningGB,8);
  await act(async()=>document.querySelector('#traceUsageOnly').click());await settle();
  assert.deepEqual(storageWrites.at(-1),{usageOnly:false});
  await act(async()=>releaseZeroStats());await settle();
  pass('entering 0 GB triggers the usage-only confirmation flow while preserving the saved GB limit and releasing the lock before stats refresh');
  console.log(JSON.stringify({ passed: true, checks, scope: 'P: actual React lifecycle components, synthetic bridge, no installed application or real data' }));
} finally {
  await act(async () => root.unmount()); dom.window.close(); delete globalThis.__operationIntent;
}
