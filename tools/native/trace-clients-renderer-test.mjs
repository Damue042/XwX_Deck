import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import esbuild from 'esbuild';
import { JSDOM } from 'jsdom';

const base = resolve(import.meta.dirname, '../..');
const dom = new JSDOM('<div id="root"></div>', { url: 'https://deck.test/' });
for (const name of ['window', 'document', 'navigator', 'HTMLElement', 'Element', 'Node', 'Event', 'CustomEvent', 'MouseEvent', 'MutationObserver', 'localStorage']) Object.defineProperty(globalThis, name, { configurable: true, value: name === 'window' ? dom.window : dom.window[name] });
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
globalThis.requestAnimationFrame = callback => setTimeout(() => callback(performance.now()), 0);
globalThis.cancelAnimationFrame = clearTimeout;
const require = createRequire(resolve(base, 'package.json'));
const React = require('react'), { act } = React, { createRoot } = require('react-dom/client');
const bridge = { booted: true, ripples: 0, toasts: [], modelClients: ['claude', 'codex'], api: {}, patch() {}, refreshStats: async () => {}, runtime: { tracingEnabled: true, clients: [
  { id: 'claude-cli', label: 'Claude', enabled: true, status: 'taken', statusText: '追踪中', detail: '' },
  { id: 'codex-cli', label: 'ChatGPT', enabled: true, status: 'taken', statusText: '追踪中', detail: '' },
  { id: 'pi', label: 'Pi', enabled: true, status: 'taken', statusText: '追踪中', detail: '' }
] } };
globalThis.__traceClientsFixture = bridge;
const bundle = await esbuild.build({ stdin: { contents: "export { SignalPage } from './src/renderer/features/trace/SignalPage'; export { TraceRecoveryActions } from './src/renderer/features/shell/TraceRecoveryActions';", resolveDir: base }, bundle: true, platform: 'node', format: 'cjs', write: false, alias: { '@': resolve(base, 'src/renderer') }, external: ['react', 'react/*', 'react-dom', 'react-dom/*'], plugins: [{ name: 'fixture', setup(build) {
  build.onResolve({ filter: /^@\/(bridge\/store|lib\/i18n|lib\/toast|components\/ui\/confirm-dialog)$/ }, args => ({ path: args.path, namespace: 'fixture' }));
  build.onResolve({ filter: /^\.\/(ParticleField|ThroughputChart|AppearanceDrawer)$/ }, args => ({ path: args.path, namespace: 'fixture' }));
  build.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({ contents:
    args.path.endsWith('store') ? 'export const useBridge=()=>globalThis.__traceClientsFixture;' :
    args.path.endsWith('i18n') ? 'export const t=s=>s;export const useLanguage=()=>{};export const getLanguage=()=>"zh-CN";' :
    args.path.endsWith('toast') ? 'export const TRACE_ACTION_EVENT="trace-action";export const clearLifecycleNotice=()=>{};export const showLifecycleNotice=()=>{};export const showToast=(title,type,key,options)=>globalThis.__traceClientsFixture.toasts.push({title,type,key,options});export const setLifecycleActionsBusy=()=>{};export const closeToast=()=>{};export const openBackups=()=>{};' :
    args.path.endsWith('confirm-dialog') ? 'export const useConfirm=()=>async()=>false;' :
    args.path.endsWith('ParticleField') ? 'export const ParticleField=()=>null;export const emitFieldRipple=()=>{globalThis.__traceClientsFixture.ripples++;};' :
    args.path.endsWith('AppearanceDrawer') ? 'import React from "react";export const AppearanceButton=({id,onClick})=>React.createElement("button",{id,onClick});export const AppearanceDrawer=()=>null;export const customBackgroundStyle=()=>({});' :
    args.path.endsWith('ThroughputChart') ? 'export const ThroughputChart=()=>null;' : 'export const ReadoutDigits=()=>null;'
  }));
} }] });
const module = { exports: {} }; new Function('require', 'module', 'exports', bundle.outputFiles[0].text)(require, module, module.exports);
const root = createRoot(document.getElementById('root'));
const render = active => act(async () => root.render(React.createElement(React.Fragment,null,React.createElement(module.exports.TraceRecoveryActions),React.createElement(module.exports.SignalPage, { active }))));
const sources = variant => [...document.querySelectorAll(`.${variant === 'idle' ? 'idle-state' : 'live-layout'} [data-client]`)].map(node => node.dataset.client);
try {
  let rejectedListener;
  bridge.api.onClientRouteDisabled = listener => { rejectedListener = listener; return () => { rejectedListener = undefined; }; };
  await render(true);
  assert.deepEqual(sources('live'), ['claude-live', 'codex-live']);
  bridge.runtime = { ...bridge.runtime, clients: bridge.runtime.clients.map(client => client.id === 'codex-cli' ? { ...client, enabled: false, status: 'idle' } : client) };
  await render(true);
  await act(async () => rejectedListener({ client: 'codex', label: 'ChatGPT', atMs: 1 }));
  const rejected = bridge.toasts.at(-1);
  assert.equal(rejected.title, '{0} 请求未接入 Trace');
  assert.match(rejected.options.description, /开关已关闭/);
  assert.equal(document.querySelector('[data-client="codex-live"]').dataset.requested, 'true');
  let toggled = '';
  bridge.api.toggleClient = async id => { toggled = id; return { ...bridge.runtime, clients: bridge.runtime.clients.map(client => client.id === id ? { ...client, enabled: true, status: 'taken' } : client) }; };
  bridge.patch = ({ runtime }) => { bridge.runtime = runtime; return true; };
  await act(async () => rejected.options.actionProps.onClick());
  await render(true);
  assert.equal(toggled, 'codex-cli');
  assert.equal(document.querySelector('[data-client="codex-live"]').dataset.requested, undefined);
  bridge.patch = () => {};
  bridge.modelClients = ['codex']; await render(true);
  assert.deepEqual(sources('idle'), ['codex-idle']); assert.deepEqual(sources('live'), ['codex-live']);
  bridge.runtime = { ...bridge.runtime, tracingEnabled: false }; await render(true);
  assert.deepEqual(sources('idle'), ['codex-idle']);
  await render(false); bridge.runtime = { ...bridge.runtime, tracingEnabled: true }; await render(true);
  assert.deepEqual(sources('live'), ['codex-live']);
  bridge.modelClients = ['claude-code', 'codex-cli', 'pi']; await render(true);
  assert.deepEqual(sources('live'), ['claude-live', 'codex-live', 'pi-live']);
  bridge.modelClients = []; await render(true);
  assert.deepEqual(sources('idle'), []); assert.deepEqual(sources('live'), []);
  bridge.traceStats={total:{tokens:165,costUsd:.003,costComplete:false,knownCostRequests:1},today:{tokens:0,costUsd:0,costComplete:false,knownCostRequests:1},week:{tokens:0,costUsd:0,costComplete:false,knownCostRequests:0},series:[]};
  await render(true);
  const readout=()=>document.querySelector('#readoutValue .sr-only').textContent;
  const click=async selector=>act(async()=>document.querySelector(selector).click());
  assert.equal(readout(),'165');
  await click('#tokenReadout');
  assert.equal(readout(),'$0.003','tiny known amount matches the dashboard precision');
  assert.equal(document.querySelector('#readoutLabel').textContent,'USD');
  assert.equal(document.querySelector('.readout-partial'),null);
  assert.doesNotMatch(document.querySelector('#tokenReadout').title,/未计价|部分|缺少|可靠|\*/);
  await click('[data-period="today"]');
  assert.equal(readout(),'$0.0000','known zero survives unrelated missing usage');
  await click('[data-period="week"]');
  assert.equal(readout(),'—','all-unknown cost remains unavailable without warnings');
  assert.equal(document.querySelector('#readoutLabel').textContent,'USD');
  await click('[data-period="total"]');
  await click('#tokenReadout');
  assert.equal(readout(),'165');
  await act(async()=>document.querySelector('#tokenReadout').dispatchEvent(new dom.window.KeyboardEvent('keydown',{key:'Enter',bubbles:true})));
  assert.equal(readout(),'$0.003');
  bridge.traceStats={...bridge.traceStats,total:{tokens:0,costUsd:0,costComplete:true,knownCostRequests:0}};await render(true);
  assert.equal(readout(),'$0.0000','empty period is a normal zero');
  assert.equal(document.querySelector('.readout-partial'),null);
  const rail = document.createElement('nav');
  rail.className = 'rail';
  rail.innerHTML = '<button id="ripple-test-rail">Trace</button>';
  document.body.append(rail);
  await click('#page-signal');
  await click('#ripple-test-rail');
  await click('#appearanceTriggerLive');
  assert.equal(bridge.ripples, 0, 'page, sidebar, statistics and appearance clicks do not emit ripples');
  bridge.api.toggleTracing = async enabled => ({ ...bridge.runtime, tracingEnabled: enabled });
  bridge.api.getState = async () => bridge.runtime;
  bridge.patch = ({ runtime }) => { bridge.runtime = runtime; root.render(React.createElement(React.Fragment,null,React.createElement(module.exports.TraceRecoveryActions),React.createElement(module.exports.SignalPage,{active:true})));return true; };
  await render(true);
  await click('#stopCaptureBtn');
  assert.equal(bridge.ripples, 1, 'stopping Trace emits exactly one immediate ripple');
  await act(async () => new Promise(resolve => setTimeout(resolve, 300)));
  await render(true);
  assert.equal(bridge.runtime.tracingEnabled, false);
  await click('#appearanceTriggerIdle');
  assert.equal(bridge.ripples, 1, 'idle appearance click does not emit a ripple');
  await click('#captureBtn');
  assert.equal(bridge.ripples, 2, 'starting Trace emits exactly one immediate ripple');
  await act(async () => new Promise(resolve => setTimeout(resolve, 300)));
  await render(true);
  assert.equal(bridge.runtime.tracingEnabled, true);
  let complete, requests = 0;
  bridge.api.toggleTracing = () => { requests++; return new Promise(resolve => { complete = resolve; }); };
  await click('#stopCaptureBtn');
  assert.equal(document.querySelector('#traceTransitionBtn'), null);
  assert.equal(document.querySelector('#stopCaptureBtn').disabled, false);
  assert.equal(document.querySelector('#stopCaptureBtn').getAttribute('aria-label'), '开启 Trace');
  assert.equal(document.querySelector('[role="status"]'), null, 'fast transitions never flash a waiting message');
  await act(async () => new Promise(resolve => setTimeout(resolve, 2900)));
  assert.equal(document.querySelector('[role="status"]'), null, 'waiting message stays absent before three seconds');
  await act(async () => new Promise(resolve => setTimeout(resolve, 200)));
  assert.equal(document.querySelector('[role="status"]'), null);
  assert.equal(document.querySelector('.trace-switch-status'), null);
  assert.equal(document.querySelector('.idle-state').hasAttribute('inert'), true);
  assert.equal(document.querySelector('.live-layout').hasAttribute('inert'), false);
  await click('#stopCaptureBtn');
  assert.equal(requests, 1, 'a newer intent is queued while the current operation finishes');
  await act(async () => complete({ ...bridge.runtime, tracingEnabled: false }));
  assert.equal(requests,2,'the queued latest intent starts without another click');
  await act(async () => complete({ ...bridge.runtime, tracingEnabled: true }));
  await act(async () => new Promise(resolve => setTimeout(resolve, 300)));
  await render(true);
  assert.equal(document.querySelector('[role="status"]'), null);
  bridge.runtime = { ...bridge.runtime, traceTransition: 'starting' }; await render(true);
  assert.equal(document.querySelector('[role="status"]'), null);
  await act(async () => new Promise(resolve => setTimeout(resolve, 3100)));
  assert.equal(document.querySelector('[role="status"]'), null);
    assert.equal(document.querySelector('#traceTransitionBtn'), null);
  bridge.runtime = { ...bridge.runtime, traceTransition: undefined }; await render(true);
  assert.equal(document.querySelector('[role="status"]'), null);
  bridge.runtime = { ...bridge.runtime, traceTransition: 'starting' }; await render(true);
  bridge.runtime = { ...bridge.runtime, traceTransition: undefined }; await render(true);
  await act(async () => new Promise(resolve => setTimeout(resolve, 3100)));
  assert.equal(document.querySelector('[role="status"]'), null, 'completed transitions cancel their delayed message');
  rail.remove();
  console.log('PASS Trace ripples: start and stop emit once; page, sidebar, statistics and appearance emit none');
  console.log('PASS delayed Trace operations reuse the original clickable switch without extra status labels or buttons');
  console.log('PASS actual Trace readout: known amount, tiny fee, known zero, unknown, period changes and keyboard toggle without stars or fallback text');
  console.log('PASS real Trace component: removal in idle/live, enabled stale runtime, navigation, alias restoration, generic clients, empty list');
} finally { await act(async () => root.unmount()); dom.window.close(); delete globalThis.__traceClientsFixture; }
