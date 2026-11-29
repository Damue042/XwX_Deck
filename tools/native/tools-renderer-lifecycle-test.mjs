import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { performance } from 'node:perf_hooks';
import esbuild from 'esbuild';
import { JSDOM } from 'jsdom';

const dom = new JSDOM('<!doctype html><div id="root"></div>', { url: 'https://xwxdeck.test/' });
for (const name of ['window', 'document', 'navigator', 'HTMLElement', 'HTMLInputElement', 'HTMLButtonElement', 'Element', 'Node', 'DocumentFragment', 'ShadowRoot', 'MutationObserver', 'Event', 'CustomEvent', 'MouseEvent', 'localStorage']) {
  Object.defineProperty(globalThis, name, { configurable: true, value: name === 'window' ? dom.window : dom.window[name] });
}
globalThis.getComputedStyle = dom.window.getComputedStyle.bind(dom.window);
globalThis.requestAnimationFrame = dom.window.requestAnimationFrame = callback => setTimeout(() => callback(performance.now()), 0);
globalThis.cancelAnimationFrame = dom.window.cancelAnimationFrame = clearTimeout;
// Base UI Switch 会创建 PointerEvent；jsdom 没有，用 MouseEvent 代替。
dom.window.PointerEvent ??= class extends dom.window.MouseEvent {};
globalThis.ResizeObserver = dom.window.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
dom.window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
const { default: React, act } = await import('react');
const { createRoot } = await import('react-dom/client');
const callbacks = new Set(), listeners = new Set(), checks = [], conversions = [], reads = [], pickers = [], cancellations = [], toasts = [];
function deferred() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
const deviceCalls = [];
const devicePayloads = [];
const linkCalls = [];
let agentTask = null;
const answers = [];
const qrWaits = [];
let failPair = true;
let failConnect = true;
const clientState = { cursor: 'none', codex: 'none', 'claude-code': 'linked', gemini: 'none' };
const phone = { id: 'p1', platform: 'ios', name: '测试 iPhone', model: 'iPhone17,3', os: '26.0', connection: 'usb', state: 'needs_setup', setup: 'developer_mode', detail: '', status: 'needs_setup', line: '', companion: false };
let deviceEvent;
let nativeSetup = 'developer_mode';
let failLaunch = true;
let trustReply = deferred();
let usbList = null;
const api = {
  onDeviceConsole(callback) { deviceEvent = callback; return () => { deviceEvent = undefined; }; },
  deviceConsole: async (action, data) => {
    deviceCalls.push(action);
    devicePayloads.push({ action, data });
    if (action === 'connect') return { session: 'session-' + data.device };
    if (action === 'iosSetup') return nativeSetup;
    if (action === 'installHelper') {
      nativeSetup = 'start_helper';
      throw Error('iPhone 拒绝启动助手。请检查 VPN 与设备管理。');
    }
    if (action === 'startHelper') {
      if (failLaunch) throw Error('iPhone 拒绝启动助手。请检查 VPN 与设备管理。');
      nativeSetup = 'ready';
      return null;
    }
    if (action === 'requestUsbTrust') return trustReply.promise;
    if (action === 'usbDevices' || action === 'devices') return usbList;
    if (action === 'start') {
      if (data?.platform === 'android') return { relay: 'ws://127.0.0.1:2/ws?k=and', devices: usbList || [], mcp: { command: '/x/XwX Deck' } };
      return { relay: 'ws://127.0.0.1:1/ws?k=test', devices: [phone], active: [], mcp: { command: '/x/XwX Deck', home: '/x/ph' } };
    }
    if (action === 'pairAndroid') {
      if (failPair) throw Error('无线配对失败：配对码错误或已过期');
      return { host: String(data.address).split(':')[0] };
    }
    if (action === 'pairAndroidQrStart') {
      return { pairing: 'qr-preview', image: 'data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%2F%3E' };
    }
    if (action === 'pairAndroidQrWait') {
      const waiting = deferred();
      qrWaits.push(waiting);
      return waiting.promise;
    }
    if (action === 'connectAndroid') {
      if (failConnect) throw Error('无线连接失败：连接被拒绝，请核对手机「无线调试」页面当前显示的 IP 地址和端口');
      const connected = { id: 'android:and1', platform: 'android', name: 'REDMI Note 15', model: '25098RA98C', os: '16', connection: 'wifi', endpoint: data.address, state: 'online', setup: '' };
      usbList = [...(usbList || []).filter(d => d.id !== connected.id), connected];
      return { id: connected.id, devices: usbList, relay: 'ws://127.0.0.1:2/ws?k=and', mcp: { command: '/x/XwX Deck' } };
    }
    if (action === 'removeDevice') {
      usbList = (usbList || []).filter(d => d.id !== data.device);
      return { devices: usbList };
    }
    if (action === 'clientTask') return agentTask;
    if (action === 'answerAgent') { answers.push(data); agentTask = agentTask && { ...agentTask, ask: undefined }; return null; }
    if (action === 'clientLinks' || action === 'linkClient') {
      if (action === 'linkClient') linkCalls.push(data);
      if (action === 'linkClient' && data.client === 'cursor') throw Error('Cursor 配置不是标准 JSON（可能含注释），原文件未修改');
      if (action === 'linkClient') clientState[data.client] = data.linked ? 'linked' : 'none';
      const clients = Object.entries(clientState).map(([id, state]) => ({ id, label: { codex: 'ChatGPT 与 Codex', 'claude-code': 'Claude Code', cursor: 'Cursor', gemini: 'Gemini CLI' }[id], icon: { codex: 'chatgpt', 'claude-code': 'claude' }[id] || id, client: id === 'claude-code' ? 'claude' : id, found: id !== 'gemini', settings: '/x/' + id, state, note: '', hint: '新开会话后生效' }));
      return action === 'linkClient' ? { hint: '新开会话后生效', clients } : clients;
    }
    return null;
  },
  fetchProviderModels: async () => { throw Error('isolated catalog unavailable'); },
  onExcelProgress: callback => { callbacks.add(callback); return () => callbacks.delete(callback); },
  convertExcelFiles: input => { const result = deferred(); conversions.push({ input, ...result }); return result.promise; },
  chooseExcelFiles: () => { const result = deferred(); pickers.push(result); return result.promise; },
  readExcelOutput: path => { const result = deferred(); reads.push({ path, ...result }); return result.promise; },
  cancelExcelConversion: jobId => { const result = deferred(); cancellations.push({ jobId, ...result }); return result.promise; },
  openExcelOutput: async () => {},
};
const providers = { version: 1, connections: ['a', 'b'].map(id => ({ id, displayName: '同名配置', adapter: 'responses', baseUrl: 'https://example.test', bearerToken: '' })), selected: { excel: 'a' }, active: { excel: 'a' } };
let bridge = { api, providers, patch: update => { bridge = { ...bridge, ...update }; for (const callback of listeners) callback(); } };
globalThis.__toolsFixture = {
  snapshot: () => bridge,
  subscribe: callback => { listeners.add(callback); return () => listeners.delete(callback); },
  toast: (...args) => toasts.push(args),
};
localStorage.setItem('xwx.excelModel.a', 'explicit-image-a');
localStorage.setItem('xwx.excelModel.b', 'explicit-image-b');
const tap = (at, x, y) => ({ at, msg: { op: 'tap', x, y } });
localStorage.setItem('xwxdeck.deviceTakes.v1:p1', JSON.stringify([
  { id: 'b', name: '登录流程', created: 2, list: [tap(0, .5, .5), tap(900, .2, .3)] },
  { id: 'a', name: '录制 1', created: 1, list: [tap(0, .1, .1)] },
]));
const rootPath = resolve(import.meta.dirname, '../..');
const bundle = await esbuild.build({ entryPoints: [resolve(rootPath, 'src/renderer/edition/tools/ToolsPage.tsx')], bundle: true, platform: 'node', format: 'cjs', write: false,
  external: ['react', 'react/*', 'react-dom', 'react-dom/*'],
  plugins: [{ name: 'isolated-bridge', setup(build) {
    const mocks = {
      '@/bridge/store': "import {useSyncExternalStore} from 'react';export function useBridge(){const f=globalThis.__toolsFixture;return useSyncExternalStore(f.subscribe,f.snapshot,f.snapshot)}",
      '@/bridge/api': 'export const isDesktop=()=>true;',
      '@/lib/toast': 'export const showToast=(...args)=>globalThis.__toolsFixture.toast(...args);export const showErrorToast=showToast;',
    };
    build.onResolve({ filter: /^@\/(bridge\/(store|api)|lib\/toast)$/ }, args => ({ path: args.path, namespace: 'fixture' }));
    build.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({ contents: mocks[args.path], loader: 'js' }));
  } }],
});
const compiled = { exports: {} };
new Function('require', 'module', 'exports', bundle.outputFiles[0].text)(createRequire(resolve(rootPath, 'package.json')), compiled, compiled.exports);
const { ToolsPage } = compiled.exports, container = document.getElementById('root'), root = createRoot(container);
const pass = name => { checks.push(name); console.log('PASS ' + name); };
const element = selector => { const value = container.querySelector(selector); assert.ok(value, selector); return value; };
const drop = paths => window.dispatchEvent(new CustomEvent('xwxdeck:excel-native-drop', { detail: paths }));
const preview = index => container.querySelectorAll('.excel-file-actions button:first-child')[index];
const finish = (job, canceled = false) => job.resolve({ canceled, results: canceled ? [] : job.input.paths.map(inputPath => ({ inputPath, ok: true, outputPath: inputPath + '.md', warnings: [] })) });
try {
  document.documentElement.dataset.platform = 'win32';
  await act(async () => { root.render(React.createElement(ToolsPage, { active: true })); });
  assert.ok([...container.querySelectorAll('.tp-home .tp-card')].some(node => node.textContent.includes('真机调试')));
  assert.equal(deviceCalls.length, 0);
  await act(async () => { [...container.querySelectorAll('.tp-home .tp-card')].find(b => b.textContent.includes('真机调试')).click(); });
  const winIos = [...container.querySelectorAll('.tp-option')].find(b => b.textContent.includes('iPhone'));
  assert.ok(winIos && !winIos.disabled);
  await act(async () => { element('.tp-back').click(); });
  pass('Windows tools opens the device console with an enabled iPhone entry');

  await act(async () => { root.render(null); });
  deviceCalls.length = 0;
  document.documentElement.dataset.platform = 'darwin';
  await act(async () => { root.render(React.createElement(ToolsPage, { active: true })); });
  assert.equal(deviceCalls.length, 0);
  assert.deepEqual([...container.querySelectorAll('.tp-home .tp-card')].map(node => node.textContent), ['Excel 转 Markdown', '真机调试']);
  assert.ok(container.querySelector('#tool-panel-excel').closest('[hidden]'));
  const entry = [...container.querySelectorAll('.tp-card')].find(button => button.textContent.includes('真机调试'));
  assert.ok(entry);
  await act(async () => { entry.click(); });
  assert.equal(deviceCalls.includes('start'), false);
  assert.equal(container.querySelector('.tp-choose h2'), null);
  const ios = [...container.querySelectorAll('.tp-option')].find(button => button.textContent.includes('iPhone'));
  const android = [...container.querySelectorAll('.tp-option')].find(button => button.textContent.includes('Android'));
  assert.ok(android && !android.disabled, 'Android workbench entry is selectable');
  assert.ok(ios);
  await act(async () => { ios.click(); });
  assert.match(element('.tp-steps li[data-state="now"]').textContent, /开发者模式/);
  // 弹层渲染在 body 下，按钮从整个文档查找。
  const button = label => [...document.querySelectorAll('button')].find(node => node.textContent.trim() === label);
  assert.equal(button('跳过'), undefined);
  assert.equal(button('重新配对'), undefined);
  assert.equal(button('取消'), undefined);
  assert.equal(container.querySelector('.tp-guide-kicker'), null);
  await act(async () => { element('.tp-back').click(); });
  assert.equal(element('.tp-root').dataset.view, 'choose', 'Back inside guide returns to the device console hub first');
  nativeSetup = 'usb_trust';
  await act(async () => { element('.tp-known-row').click(); });
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.equal(deviceCalls.filter(op => op === 'requestUsbTrust').length, 1);
  assert.equal(button('跳过'), undefined); assert.equal(button('打开访达'), undefined); assert.equal(button('安装'), undefined);
  await act(async () => { trustReply.reject(new Error('手机拒绝了配对')); });
  assert.match(element('[role="alert"]').textContent, /拒绝/);
  trustReply = deferred();
  await act(async () => { button('重试连接').click(); });
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.equal(deviceCalls.filter(op => op === 'requestUsbTrust').length, 2);
  await act(async () => { nativeSetup = 'install_helper'; trustReply.resolve(nativeSetup); });
  assert.match(element('.tp-steps li[data-state="now"]').textContent, /安装 XwX Phone/);
  assert.ok(button('安装'));
  pass('wired trust starts in Deck, reports denial and advances after phone confirmation');
  assert.ok(button('安装'));
  await act(async () => { button('跳过').click(); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.ok(button('继续安装'));
  assert.equal(deviceCalls.includes('installHelper'), false);
  await act(async () => { button('继续安装').click(); });
  assert.equal(deviceCalls.filter(op => op === 'installHelper').length, 1);
  assert.equal(element('.tp-root').dataset.view, 'guide');
  assert.match(element('[role="alert"]').textContent, /VPN 与设备管理/);
  assert.ok(button('重试启动')); assert.equal(button('跳过'), undefined);
  assert.equal(deviceCalls.includes('startHelper'), false);
  await act(async () => { button('重试启动').click(); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  failLaunch = false;
  await act(async () => { button('重试启动').click(); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  await act(async () => { element('button[aria-label="更多"]').click(); });
  for (const label of ['重新配对','重新配置设备','重启设备服务']) assert.equal(button(label), undefined);
  assert.equal(button('回放录制'), undefined, 'replay is no longer hidden in the More menu');
  await act(async () => { document.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
  assert.equal(container.querySelector('.tp-pop'), null, 'Escape dismisses open control popovers');
  await act(async () => { element('button[aria-label="更多"]').click(); });
  assert.ok(container.querySelector('.tp-pop'));
  await act(async () => { document.body.dispatchEvent(new dom.window.Event('pointerdown', { bubbles: true })); });
  assert.equal(container.querySelector('.tp-pop'), null, 'outside click dismisses open control popovers');
  assert.ok(element('.tp-log button[aria-label="打开日志目录"]'));
  const takeNames = () => [...container.querySelectorAll('.tp-takes li b')].map(node => node.textContent);
  assert.deepEqual(takeNames(), ['登录流程', '录制 1'], 'saved takes for this phone are listed');
  assert.match(element('.tp-take').textContent, /登录流程.*2 步/, 'the newest take is ready to replay below the controls');
  await act(async () => { element('.tp-takes li:nth-child(2) .tp-take-row').click(); });
  assert.match(element('.tp-take').textContent, /录制 1.*1 步/, 'choosing a take updates the replay bar');
  await act(async () => { element('button[aria-label="重命名录制 1"]').click(); });
  const nameInput = element('.tp-take-name');
  await act(async () => {
    Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value').set.call(nameInput, '首页巡检');
    nameInput.dispatchEvent(new dom.window.FocusEvent('focusout', { bubbles: true }));
  });
  assert.deepEqual(takeNames(), ['登录流程', '首页巡检']);
  assert.match(localStorage.getItem('xwxdeck.deviceTakes.v1:p1'), /首页巡检/, 'renamed takes persist for the device');
  await act(async () => { element('button[aria-label="操作录制"]').click(); });
  assert.match(element('.tp-take').textContent, /录制中.*0 步/);
  await act(async () => { button('完成录制').click(); });
  assert.deepEqual(takeNames(), ['登录流程', '首页巡检'], 'an empty take is not added');
  assert.match(element('.tp-log').textContent, /未录到操作/);
  await act(async () => { element('button[aria-label="删除登录流程"]').click(); });
  assert.deepEqual(takeNames(), ['首页巡检']);
  assert.doesNotMatch(localStorage.getItem('xwxdeck.deviceTakes.v1:p1'), /登录流程/);
  pass('only installation can be skipped; resume installs directly, a refused launch retries without reinstalling, and saved takes list, rename and delete per phone');
  // 接入客户端：每行一个开关。客户端管理中的客户端排在前面，未检测到的客户端不显示。
  bridge.patch({ modelClients: ['codex', 'claude'] });
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  const linkRows = () => [...document.querySelectorAll('.tp-links li')].map(row => [row.querySelector('b').textContent, row.querySelector('[role="switch"]').getAttribute('aria-checked')]);
  assert.deepEqual(linkRows(), [['ChatGPT 与 Codex', 'false'], ['Claude Code', 'true'], ['Cursor', 'false']]);
  assert.equal(document.querySelectorAll('.tp-links small').length, 0, 'rows stay icon, name and switch until something happens');
  assert.equal(document.querySelector('.tp-links-more'), null, 'undetected clients are not shown');
  assert.equal(linkRows().some(([label]) => label === 'Gemini CLI'), false, 'undetected Gemini CLI stays hidden');
  const linkSwitch = label => [...document.querySelectorAll('.tp-links li')].find(row => row.textContent.includes(label)).querySelector('[role="switch"]');
  await act(async () => { linkSwitch('ChatGPT').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(linkCalls.at(-1), { client: 'codex', platform: 'ios', device: 'p1', linked: true });
  assert.deepEqual(linkRows()[0], ['ChatGPT 与 Codex', 'true']);
  assert.match(linkSwitch('ChatGPT').closest('li').textContent, /新开会话后生效/);
  assert.match(element('.tp-log').textContent, /已接入 ChatGPT 与 Codex/);
  await act(async () => { linkSwitch('Cursor').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.match(document.querySelector('.tp-links small[data-failed="true"]').textContent, /原文件未修改/, 'a failed write keeps its real reason on the row');
  assert.equal(linkSwitch('Cursor').getAttribute('aria-checked'), 'false', 'the same switch retries');
  await act(async () => { linkSwitch('Claude Code').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(linkCalls.at(-1), { client: 'claude-code', platform: 'ios', device: 'p1', linked: false });
  await act(async () => { document.querySelector('.tp-sheet-close').click(); });
  assert.equal(document.querySelector('.tp-links'), null);
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.ok(document.querySelector('.tp-links'));
  await act(async () => { document.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
  assert.equal(document.querySelector('.tp-links'), null, 'Escape closes the client links dialog');
  pass('each client is one switch that writes its MCP entry directly, managed clients come first and failures stay retryable');
  // AI 请求确认和交还：在日志栏上方就地回应，备注随回答发出。
  agentTask = { device: 'p1', agent: 'Codex', title: '登录', state: 'working', generation: 'g1', ask: { id: 'a1', kind: 'approval', text: '修改显示语言' } };
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 1100)); });
  assert.match(element('.tp-ask').textContent, /Codex 请求确认.*修改显示语言/);
  await act(async () => {
    const note = element('.tp-ask input');
    Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value').set.call(note, '改完记得恢复');
    note.dispatchEvent(new dom.window.Event('input', { bubbles: true }));
  });
  await act(async () => { button('允许').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(answers.at(-1), { device: 'p1', id: 'a1', approved: true, note: '改完记得恢复' });
  assert.equal(document.querySelector('.tp-ask'), null);
  agentTask = { ...agentTask, ask: { id: 'h1', kind: 'handoff', text: '请输入验证码' } };
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 1100)); });
  assert.match(element('.tp-ask').textContent, /请你在手机上完成.*请输入验证码/);
  await act(async () => { button('完成，交还 AI').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(answers.at(-1), { device: 'p1', id: 'h1', approved: true, note: '' });
  assert.match(element('.tp-log').textContent, /已交还给 Codex/);
  agentTask = null;
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 1100)); });
  pass('AI approval and handoff are answered in place with an optional note');
  // The picture can stall while the device still reports ready. The page must keep offering a way out.
  assert.match(element('.tp-screen-note').textContent, /正在读取画面/);
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 12100)); });
  assert.match(element('.tp-screen-note').textContent, /长时间没有发送画面/);
  assert.ok(button('重启 XwX Phone'));
  assert.ok(button('重启手机'));
  const second = { ...phone, id: 'p2', name: '第二台 iPhone', state: 'online', setup: '' };
  usbList = [{ ...phone, state: 'online', setup: '' }, second];
  const openSwitcher = async () => {
    const trigger = element('.tp-switch');
    await act(async () => {
      trigger.dispatchEvent(new dom.window.MouseEvent('pointerdown', { bubbles: true, button: 0 }));
      trigger.dispatchEvent(new dom.window.MouseEvent('mousedown', { bubbles: true, button: 0 }));
      trigger.click();
      await new Promise(resolve => setTimeout(resolve, 20));
    });
    return [...document.querySelectorAll('.tp-switch-item')];
  };
  let items = await openSwitcher();
  assert.deepEqual(items.map(item => item.querySelector('b').textContent), ['测试 iPhone', '第二台 iPhone', '配对新的 iPhone / iPad', '连接新的 Android 设备']);
  await act(async () => { items[1].click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.tp-switch').textContent, /第二台 iPhone/);
  const lastDisconnect = devicePayloads.findLastIndex(call => call.action === 'disconnect');
  const newConnect = devicePayloads.findLastIndex(call => call.action === 'connect' && call.data.device === 'p2');
  assert.deepEqual(devicePayloads[lastDisconnect].data, { session: 'session-p1' });
  assert.ok(newConnect > lastDisconnect, 'release the previous session before switching phones');
  items = await openSwitcher();
  await act(async () => { items.find(item => item.textContent.includes('配对新的 iPhone')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  assert.match(element('.tp-switch').textContent, /配对新设备/);
  assert.match(element('.tp-guide').textContent, /首次用 USB.*同一局域网/);
  const third = { ...phone, id: 'p3', name: '新 iPad', state: 'needs_setup', setup: 'developer_mode' };
  usbList = [{ ...phone, state: 'online', setup: '' }, second, third];
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  assert.match(element('.tp-switch').textContent, /新 iPad/);
  pass('a stalled picture offers recovery, and the device name switches phones or pairs a new one');
  // Android 无线配对、连接重试、接入客户端与 AI 询问，以及离线无线设备重连。
  items = await openSwitcher();
  await act(async () => { items.find(item => item.textContent.includes('连接新的 Android 设备')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  await act(async () => { button('无线调试').click(); });
  // 扫码是默认配对方式：先生成二维码，再等手机确认；失败在原按钮上重试。
  assert.ok(button('生成二维码'), 'Android 11 及以上默认显示扫码入口');
  assert.equal(container.querySelector('input[aria-label="配对地址"]'), null, 'the scan method is selected by default');
  await act(async () => { button('生成二维码').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(qrWaits.length, 1, 'scan starts by issuing one QR');
  assert.match(element('.tp-qr img').getAttribute('src'), /^data:image\/svg\+xml/, 'the QR is drawn inside the guide');
  assert.match(element('.tp-qr p').textContent, /正在等待手机确认/);
  assert.match(element('.tp-step-hint').textContent, /使用二维码配对设备/);
  assert.equal(button('生成二维码'), undefined, 'the primary action is hidden while waiting');
  assert.equal(button('配对'), undefined, 'the QR replaces the pairing code form');
  assert.equal(container.querySelector('input[aria-label="配对地址"]'), null);
  assert.equal(button('已经配对过？直接连接').disabled, false, 'the waiting state does not block switching steps');
  await act(async () => { button('已经配对过？直接连接').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(container.querySelector('.tp-qr'), null);
  assert.ok(element('input[aria-label="连接地址"]'), 'switching to connect drops the QR');
  await act(async () => { button('使用配对码').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(element('input[aria-label="配对地址"]'), 'the pairing code form is one click away');
  assert.equal(button('生成二维码'), undefined);
  await act(async () => { qrWaits[0].reject(Error('stale wait')); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(container.querySelector('[role="alert"]'), null, 'a wait abandoned by switching never surfaces later');
  await act(async () => { button('扫码配对').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.tp-qr p').textContent, /正在等待手机确认/);
  await act(async () => { button('使用配对码').click(); qrWaits[1].reject(Error('stale wait')); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(container.querySelector('.tp-qr'), null);
  assert.equal(container.querySelector('[role="alert"]'), null, 'a cancelled wait never surfaces later');
  assert.ok(element('input[aria-label="配对地址"]'), 'switching back restores the pairing code form');
  await act(async () => { button('扫码配对').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { qrWaits[2].reject(Error('二维码已过期，请重新生成')); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('[role="alert"]').textContent, /二维码已过期/);
  assert.equal(container.querySelector('.tp-qr'), null);
  assert.ok(button('生成二维码'), 'a failed scan retries on the same button');
  // Android 10 没有「无线调试」的二维码入口。
  usbList = [...(usbList || []), { id: 'android:old', platform: 'android', name: '旧 Android', model: 'MI 9', os: '10', connection: 'usb', state: 'needs_setup', setup: 'developer_mode' }];
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  assert.equal(button('生成二维码'), undefined, 'Android 10 hides the QR entry');
  assert.ok(element('input[aria-label="配对地址"]'), 'Android 10 falls back to the pairing code form');
  usbList = (usbList || []).filter(d => d.id !== 'android:old');
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  assert.ok(button('生成二维码'), 'the scan entry returns for the waiting new device');
  // 手机确认后直接选中设备并进入画面。
  await act(async () => { button('生成二维码').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { qrWaits[3].resolve({ id: 'android:and1', devices: [{ id: 'android:and1', platform: 'android', name: 'REDMI Note 15', model: '25098RA98C', os: '16', connection: 'wifi', endpoint: '192.0.2.23:41567', state: 'online', setup: '' }], relay: 'ws://127.0.0.1:2/ws?k=and', mcp: { command: '/x/XwX Deck' } }); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live', 'a confirmed QR selects the device');
  // 回到引导页继续验证配对码和连接重试。
  items = await openSwitcher();
  await act(async () => { items.find(item => item.textContent.includes('连接新的 Android 设备')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { button('无线调试').click(); });
  await act(async () => { button('使用配对码').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  const setInput = (selector, val) => {
    const inp = element(selector);
    Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value').set.call(inp, val);
    inp.dispatchEvent(new dom.window.Event('input', { bubbles: true }));
  };
  await act(async () => { setInput('input[aria-label="配对地址"]', '192.0.2.23:38912'); setInput('input[aria-label="6 位配对码"]', '123456'); });
  await act(async () => { button('配对').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('[role="alert"]').textContent, /配对码错误/);
  assert.equal(element('input[aria-label="配对地址"]').value, '192.0.2.23:38912', 'failed pair preserves user input');
  failPair = false;
  await act(async () => { button('配对').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('input[aria-label="连接地址"]').value, '192.0.2.23:', 'successful pair pre-fills host for connection');
  await act(async () => { setInput('input[aria-label="连接地址"]', '192.0.2.23:41567'); });
  await act(async () => { button('连接设备').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('[role="alert"]').textContent, /连接被拒绝/);
  failConnect = false;
  await act(async () => { button('连接设备').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.match(element('.tp-switch').textContent, /REDMI Note 15/);
  assert.match(element('.tp-head-sub').textContent, /无线.*Android 16/);
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { linkSwitch('Claude Code').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.deepEqual(linkCalls.at(-1), { client: 'claude-code', platform: 'android', device: 'android:and1', linked: true });
  await act(async () => { document.querySelector('.tp-sheet-close').click(); });
  agentTask = { device: 'android:and1', agent: 'Codex', title: '检查设置', state: 'working', generation: 'ga1', ask: { id: 'aa1', kind: 'approval', text: '开启无线调试开关' } };
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 1100)); });
  assert.match(element('.tp-ask').textContent, /Codex 请求确认.*开启无线调试开关/);
  await act(async () => { button('允许').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(answers.at(-1), { device: 'android:and1', id: 'aa1', approved: true, note: '' });
  agentTask = null;
  // 无线设备离线后回退到重连步骤并保留保存的 endpoint。
  usbList = usbList.map(d => d.id === 'android:and1' ? { ...d, state: 'offline' } : d);
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  await act(async () => { items = await openSwitcher(); items.find(i => i.textContent.includes('REDMI Note 15')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('input[aria-label="连接地址"]').value, '192.0.2.23:41567');
  assert.ok(button('重新连接'));
  assert.equal(button('移除设备'), undefined);
  // 返回「真机调试」首页后通过设备行的更多菜单移除已配对设备；再点返回回到「工具」首页。
  await act(async () => { element('.tp-back').click(); });
  assert.equal(element('.tp-root').dataset.view, 'choose');
  await act(async () => { element('[aria-label="REDMI Note 15 的更多操作"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { document.querySelector('.tp-remove-item').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(container.textContent.includes('REDMI Note 15'), false);
  assert.equal(element('.tp-root').dataset.view, 'choose');
  await act(async () => { element('.tp-back').click(); });
  assert.ok(container.querySelector('.tp-card'), 'Back on the device console hub returns to the tools overview');
  pass('Android wireless pairing, retry, client linking, AI ask and offline reconnect work end to end');
  pass('device service starts only after an explicit click and maps setup steps to the guide');
  await act(async () => { button('Excel 转 Markdown').click(); });
  assert.equal(element('#tool-panel-excel').closest('[hidden]'), null);
  await act(async () => { drop(['/a.xlsx', '/b.csv']); drop(['/duplicate.xlsx']); });
  assert.equal(conversions.length, 1); assert.deepEqual(conversions[0].input.paths, ['/a.xlsx', '/b.csv']);
  assert.equal(conversions[0].input.providerId, 'a'); assert.equal(conversions[0].input.modelId, 'explicit-image-a'); assert.equal(conversions[0].input.vlmEnabled, true);
  pass('two drops in the same React event batch start exactly one job and preserve the explicit model despite catalog failure');
  await act(async () => { finish(conversions[0]); });
  await act(async () => { preview(0).click(); preview(1).click(); });
  assert.match(preview(1).textContent, /读取中/);
  await act(async () => { reads[1].resolve('newer B'); });
  await act(async () => { reads[0].resolve('older A'); });
  assert.equal(element('#excelPreviewText').textContent, 'newer B');
  pass('out-of-order real component preview completions retain the latest selected file');
  await act(async () => { preview(0).click(); element('#excelPreviewClose').click(); });
  await act(async () => { reads[2].resolve('closed A'); });
  assert.equal(element('#excelPreview').dataset.open, 'false');
  await act(async () => { preview(1).click(); element('#excelResetBtn').click(); });
  await act(async () => { reads[3].resolve('previous batch B'); });
  assert.equal(element('#excelPreview').dataset.open, 'false'); assert.equal(container.querySelectorAll('.excel-file').length, 0);
  pass('closing a preview or starting a fresh batch invalidates pending reads without reopening old content');
  await act(async () => { element('#excelChooseBtn').click(); element('#excelChooseBtn').click(); });
  assert.equal(pickers.length, 1); assert.equal(element('#excelChooseBtn').disabled, true);
  await act(async () => { bridge.patch({ providers: { ...bridge.providers, selected: { excel: 'b' }, active: { excel: 'b' } } }); });
  await act(async () => { pickers[0].resolve(['/current.csv']); });
  assert.equal(conversions.length, 2); assert.equal(conversions[1].input.providerId, 'b'); assert.equal(conversions[1].input.modelId, 'explicit-image-b');
  pass('only one native picker opens, and its completion uses the current provider and that provider’s saved model atomically');
  await act(async () => { element('#excelCancelBtn').click(); element('#excelCancelBtn').click(); });
  assert.equal(cancellations.length, 1); assert.equal(cancellations[0].jobId, conversions[1].input.jobId); assert.equal(element('#excelCancelBtn').disabled, true);
  await act(async () => { cancellations[0].reject(Error('isolated cancellation failure')); });
  assert.equal(element('#excelCancelBtn').disabled, false); assert.ok(toasts.some(args => args[0] === '取消失败，请重试'));
  await act(async () => { element('#excelCancelBtn').click(); cancellations[1].resolve(); });
  assert.equal(element('#excelCancelBtn').disabled, true);
  await act(async () => { finish(conversions[1], true); });
  assert.equal(container.querySelector('#excelCancelBtn'), null); assert.match(element('#excelFileList').textContent, /已取消/);
  pass('cancellation cannot double-submit; failures allow retry, and successful cancellation stays visible until the job ends');
  await act(async () => { element('#excelResetBtn').click(); element('#excelChooseBtn').click(); });
  assert.equal(pickers.length, 2);
  await act(async () => { drop(['/newer-drop.csv']); });
  await act(async () => { pickers[1].resolve(['/older-picker.csv']); });
  assert.equal(conversions.length, 3); assert.deepEqual(conversions[2].input.paths, ['/newer-drop.csv']);
  await act(async () => { finish(conversions[2]); });
  for (const callback of callbacks) await act(async () => { callback({ jobId: conversions[0].input.jobId, fileIndex: 0, event: { phase: 'parsing' } }); });
  assert.match(element('#excelFileList').textContent, /已完成/);
  pass('a newer drop supersedes an older open picker, and late progress from a previous job cannot rewrite finished rows');
  await act(async () => { preview(0).click(); }); const priorToasts = toasts.length;
  await act(async () => { root.unmount(); reads.at(-1).reject(Error('stale read after unmount')); });
  assert.equal(toasts.length, priorToasts); assert.equal(callbacks.size, 0);
  pass('unmount removes progress subscriptions and suppresses stale preview failures');
  console.log(JSON.stringify({ passed: true, checks, scope: 'actual React ToolsPage and shared controls in jsdom with deferred bridge operations; no desktop/WebView/file picker or platform authorization claim' }));
} finally { await act(async () => { root.unmount(); }); dom.window.close(); delete globalThis.__toolsFixture; }
