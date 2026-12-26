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
const frameSockets = [];
globalThis.WebSocket = dom.window.WebSocket = class {
  constructor(url) { this.url = url; frameSockets.push(this); }
  close() { this.closed = true; this.onclose?.(); }
};
const { default: React, act } = await import('react');
const { createRoot } = await import('react-dom/client');
const callbacks = new Set(), listeners = new Set(), checks = [], conversions = [], reads = [], pickers = [], cancellations = [], toasts = [];
function deferred() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
const deviceCalls = [];
const devicePayloads = [];
const heroSmsCalls = [];
let heroSmsConfigured = false;
let heroSmsKey = '';
let heroSmsBalance = 25.5;
let heroSmsActive = [];
let heroSmsRents = [];
let heroSmsHistory = [];
const heroSmsPriceDeferreds = [];
const linkCalls = [];
let agentTask = null;
const answers = [];
const qrWaits = [];
let failPair = true;
let failConnect = true;
let failHarmonyConnect = true;
let failIosStart = '';
const clientState = { cursor: 'none', codex: 'none', 'claude-code': 'linked', gemini: 'none' };
let noClients = false;
let cursorFail = true;
const customClients = [];
const phone = { id: 'p1', platform: 'ios', name: '测试 iPhone', model: 'iPhone17,3', os: '26.0', connection: 'usb', state: 'needs_setup', setup: 'developer_mode', detail: '', status: 'needs_setup', line: '', companion: false };
let deviceEvent;
let nativeSetup = 'developer_mode';
let failLaunch = true;
let failInstall = 'launch';
let installReply = null;
let trustReply = deferred();
let usbList = null;
let deviceRefreshBlocked;
const api = {
  onDeviceConsole(callback) { deviceEvent = callback; return () => { deviceEvent = undefined; }; },
  deviceConsole: async (action, data) => {
    deviceCalls.push(action);
    devicePayloads.push({ action, data });
    if (action === 'connect') return { session: 'session-' + data.device };
    if (action === 'iosSetup') return nativeSetup;
    if (action === 'installHelper') {
      if (installReply) return installReply.promise;
      if (failInstall === 'launch') {
        nativeSetup = 'start_helper';
        throw Error('iPhone 拒绝启动助手。请检查 VPN 与设备管理。');
      }
      if (failInstall === 'download') {
        throw Error('下载 XwX-Phone.ipa 超时，请重试。');
      }
      nativeSetup = 'ready';
      return null;
    }
    if (action === 'startHelper') {
      if (failLaunch) throw Error('iPhone 拒绝启动助手。请检查 VPN 与设备管理。');
      nativeSetup = 'ready';
      return null;
    }
    if (action === 'requestUsbTrust') return trustReply.promise;
    if (action === 'deviceHubAvailable') return true;
    if (action === 'usbDevices' || action === 'devices') return deviceRefreshBlocked?.promise ?? usbList;
    if (action === 'start') {
      if (data?.platform === 'harmony') return { relay: 'ws://127.0.0.1:3/ws?k=hmos', relays: { harmony: 'ws://127.0.0.1:3/ws?k=hmos' }, devices: usbList || [], mcp: { command: '/x/XwX Deck' } };
      if (data?.platform === 'android') return { relay: 'ws://127.0.0.1:2/ws?k=and', devices: usbList || [], mcp: { command: '/x/XwX Deck' } };
      if (failIosStart) throw Error(failIosStart);
      return { relay: 'ws://127.0.0.1:1/ws?k=test', devices: usbList ?? [phone], deviceHubAvailable: true, active: [], mcp: { command: '/x/XwX Deck', home: '/x/ph' } };
    }
    if (action === 'retryHarmonyAuth') {
      usbList = (usbList || []).map(d => d.id === data.device ? { ...d, state: 'online', setup: '' } : d);
      return { devices: usbList };
    }
    if (action === 'connectHarmony') {
      if (failHarmonyConnect) throw Error('连接鸿蒙无线调试失败：请确认地址和端口');
      const connected = { id: 'harmony:hmos-wifi', platform: 'harmony', osFamily: 'harmony', name: 'HUAWEI Mate 60', model: 'BRA-AL00', os: '7.0.0', connection: 'wifi', endpoint: data.address, state: 'online', setup: '' };
      usbList = [...(usbList || []).filter(d => d.id !== connected.id), connected];
      return { id: connected.id, devices: usbList, relay: 'ws://127.0.0.1:3/ws?k=hmos', mcp: { command: '/x/XwX Deck' } };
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
      return data.platform === 'ios' ? {} : { devices: usbList };
    }
    if (action === 'floatState') return { open: false, device: null, alwaysOnTop: true };
    if (action === 'openFloat') return { open: true, device: data?.device?.id, alwaysOnTop: true };
    if (action === 'focusFloat') return { open: true };
    if (action === 'closeFloat') return null;
    if (action === 'displayMetrics') return null;
    if (action === 'clientTask') return agentTask;
    if (action === 'answerAgent') { answers.push(data); agentTask = agentTask && { ...agentTask, ask: undefined }; return null; }
    if (action === 'mcpLaunch') {
      return { entry: 'xwx-phone', command: '/x/XwX Deck', args: ['--device-mcp', data.platform, data.device] };
    }
    if (action === 'chooseClientConfigFile') {
      return '/custom/my-ide/mcp.json';
    }
    if (action === 'clientLinks' || action === 'linkClient' || action === 'linkCustomClient') {
      if (action === 'linkClient') linkCalls.push(data);
      if (action === 'linkClient' && data.client === 'cursor' && cursorFail) throw Error('Cursor 配置不是标准 JSON（可能含注释），原文件未修改');
      if (action === 'linkClient' && data.client in clientState) clientState[data.client] = data.linked ? 'linked' : 'none';
      if (action === 'linkCustomClient') {
        const label = 'my-ide/mcp.json';
        if (!customClients.some(c => c.id === 'custom-demo')) {
          customClients.push({ id: 'custom-demo', label, icon: 'custom', client: '', found: true, custom: true, settings: data.path, state: 'linked', note: '', hint: '重启应用后生效' });
        }
      }
      const clients = noClients ? [] : [
        ...Object.entries(clientState).map(([id, state]) => ({ id, label: { codex: 'ChatGPT 与 Codex', 'claude-code': 'Claude Code', cursor: 'Cursor', gemini: 'Gemini CLI' }[id], icon: { codex: 'chatgpt', 'claude-code': 'claude' }[id] || id, client: id === 'claude-code' ? 'claude' : id, found: id !== 'gemini', settings: '/x/' + id, state, note: '', hint: '新开会话后生效' })),
        ...customClients,
      ];
      if (action === 'linkCustomClient') return { id: 'custom-demo', label: 'my-ide/mcp.json', hint: '重启应用后生效', clients };
      return action === 'linkClient' ? { hint: '新开会话后生效', clients } : clients;
    }
    return null;
  },
  heroSms: async (action, data) => {
    heroSmsCalls.push({ action, data });
    if (action === 'getConfig') {
      return { configured: heroSmsConfigured, apiKey: heroSmsKey, baseUrl: '', defaultBaseUrl: 'https://hero-sms.com/stubs/handler_api.php', defaultMaxPrice: null, recentServices: [] };
    }
    if (action === 'saveConfig') {
      heroSmsKey = String(data?.apiKey || '').trim();
      heroSmsConfigured = heroSmsKey.length > 0;
      return {
        configured: heroSmsConfigured,
        apiKey: heroSmsKey,
        baseUrl: String(data?.baseUrl || ''),
        defaultBaseUrl: 'https://hero-sms.com/stubs/handler_api.php',
        defaultMaxPrice: null,
        recentServices: [],
      };
    }
    if (action === 'getBalance') return { balance: heroSmsBalance, raw: `ACCESS_BALANCE:${heroSmsBalance}` };
    if (action === 'getCatalog') {
      return {
        countries: [
          { id: 187, name: '美国', eng: 'USA', chn: '美国', rent: true, retry: true, multiService: true },
          { id: 52, name: '泰国', eng: 'Thailand', chn: '泰国', rent: true, retry: true, multiService: true },
          { id: 16, name: '英国', eng: 'United Kingdom', chn: '英国', rent: true, retry: true, multiService: true },
        ],
        services: [
          { code: 'zzx', name: 'Random Obscure App' },
          { code: 'wx', name: 'Apple' },
          { code: 'acz', name: 'Claude ' },
          { code: 'tg', name: 'Telegram' },
          { code: 'dr', name: 'OpenAI' },
        ],
        operatorsByCountry: {
          '187': ['tmobile', 'physic', 'verizon'],
          '16': ['ee', 'vodafone'],
        },
        fetchedAt: 1700000000,
        cached: false,
      };
    }
    if (action === 'getOperators') {
      if (data?.country === 16 && data?.service === 'wx') {
        return {
          country: 16,
          service: 'wx',
          operators: [],
          recommendedOperator: 'any',
          operatorOffers: [
            { code: 'any', count: 900, price: 0.30, retailPrice: 0.50, rate: 8, priceTiers: [{ price: 0.30, priceRaw: '0.3000', count: 900 }] },
          ],
        };
      }
      if (data?.country === 52 && data?.service === 'wx') {
        return {
          country: 52,
          service: 'wx',
          operators: ['truemove', 'dtac'],
          recommendedOperator: 'truemove',
          operatorOffers: [
            {
              code: 'truemove',
              count: 140,
              price: 0.65,
              retailPrice: 0.90,
              rate: 73,
              share: 62,
              priceTiers: [
                { price: 0.65, priceRaw: '0.6500', count: 90 },
                { price: 0.85, priceRaw: '0.8500', count: 60 },
                { price: 1.10, priceRaw: '1.1000', count: 50 },
              ],
            },
            {
              code: 'dtac',
              count: 80,
              price: 0.55,
              retailPrice: 0.80,
              rate: 48,
              share: 25,
              priceTiers: [
                { price: 0.55, priceRaw: '0.5500', count: 80 },
              ],
            },
            {
              code: 'any',
              count: 220,
              price: 0.65,
              retailPrice: 0.90,
              rate: null,
              priceTiers: [
                { price: 0.55, priceRaw: '0.5500', count: 80 },
                { price: 0.65, priceRaw: '0.6500', count: 90 },
                { price: 1.10, priceRaw: '1.1000', count: 50 },
              ],
            },
          ],
        };
      }
      return {
        country: data?.country,
        operators: data?.country === 187 ? ['tmobile', 'physic', 'verizon'] : [],
        countryOperators: { '187': ['tmobile', 'physic', 'verizon'], '16': ['ee', 'vodafone'] },
      };
    }
    if (action === 'getActivationPrices') {
      const pending = deferred();
      heroSmsPriceDeferreds.push({ service: data?.service, ...pending });
      return pending.promise;
    }
    if (action === 'requestNumber') {
      heroSmsBalance = Number((heroSmsBalance - 0.45).toFixed(2));
      const isSlowThailand = data.country === 52;
      const thSeq = heroSmsCalls.filter(c => c.action === 'requestNumber' && c.data?.country === 52).length;
      const createdAt = isSlowThailand
        ? new Date(Date.now() - 180_000).toISOString()
        : new Date().toISOString();
      const order = {
        id: isSlowThailand ? `act-th-${thSeq}` : 'act-501',
        phone: isSlowThailand ? `6681234560${thSeq}` : '12025550199',
        service: data.service,
        serviceName: data.service === 'dr' ? 'OpenAI' : data.service === 'wx' ? 'Apple' : 'Telegram',
        countryId: data.country,
        countryName: isSlowThailand ? '泰国' : '美国',
        cost: typeof data.maxPrice === 'number' ? data.maxPrice : (isSlowThailand ? 0.65 : 0.45),
        operator: data.operator || 'any',
        canRetry: true,
        status: 'waiting',
        code: null,
        smsText: null,
        codes: [],
        createdAt,
        expiresAt: new Date(Date.now() + 1020_000).toISOString(),
      };
      heroSmsActive = [order];
      heroSmsHistory = [{ id: order.id, kind: 'activation', phone: order.phone, service: order.service, serviceName: order.serviceName, countryId: order.countryId, countryName: order.countryName, cost: order.cost, status: 'waiting', code: null, smsText: null, codes: [], createdAt: order.createdAt, updatedAt: order.createdAt, endDate: order.expiresAt, operator: order.operator, rentHours: null }, ...heroSmsHistory];
      return order;
    }
    if (action === 'listActiveActivations') return { items: heroSmsActive };
    if (action === 'pollActivation') {
      if (String(data.id).startsWith('act-th-')) {
        return { id: data.id, status: 'waiting', code: null, codes: [], smsText: null, dateTime: null, raw: 'STATUS_WAIT_CODE' };
      }
      const armedRetry = heroSmsCalls.some(c => c.action === 'setActivationStatus' && c.data?.id === data.id && c.data?.status === 3);
      const nextCode = armedRetry ? '987654' : '654321';
      const nextCodes = armedRetry ? ['654321', '987654'] : ['654321'];
      heroSmsActive = heroSmsActive.map(o => o.id === data.id ? { ...o, status: 'received', code: nextCode, smsText: `Your code is ${nextCode}`, codes: nextCodes } : o);
      heroSmsHistory = heroSmsHistory.map(h => h.id === data.id ? { ...h, status: 'received', code: nextCode, codes: nextCodes } : h);
      return { id: data.id, status: 'received', code: nextCode, codes: nextCodes, smsText: `Your code is ${nextCode}`, dateTime: new Date().toISOString(), raw: `STATUS_OK:${nextCode}` };
    }
    if (action === 'setActivationStatus') {
      if (data.status === 3) {
        return { id: data.id, status: 'waiting_retry', raw: 'ACCESS_RETRY_GET' };
      }
      heroSmsActive = heroSmsActive.filter(o => o.id !== data.id);
      heroSmsHistory = heroSmsHistory.map(h => h.id === data.id ? { ...h, status: data.status === 6 ? 'finished' : 'canceled' } : h);
      return { id: data.id, status: data.status === 6 ? 'finished' : 'canceled', raw: 'ACCESS_ACTIVATION' };
    }
    if (action === 'getRentCatalog') {
      return {
        time: Number(data?.time ?? 24),
        selectedCountry: Number(data?.country ?? 187),
        countries: [{ id: 187, name: '美国', eng: 'USA' }],
        operators: ['any', 'tmobile'],
        services: [{ code: 'full', name: '全业务（任意服务）', cost: 6.5, retailCost: null, quant: 10 }],
      };
    }
    if (action === 'rentNumber') {
      heroSmsBalance = Number((heroSmsBalance - 6.5).toFixed(2));
      const rent = {
        id: 'rent-901', phone: '12025550888', service: data.service, serviceName: '全业务（任意服务）',
        countryId: data.country, countryName: '美国', operator: 'any', endDate: '2026-12-03 12:00:00',
        cost: 6.5, status: 'active', rentHours: data.time, createdAt: new Date().toISOString(),
      };
      heroSmsRents = [rent];
      heroSmsHistory = [{ id: rent.id, kind: 'rent', phone: rent.phone, service: rent.service, serviceName: rent.serviceName, countryId: rent.countryId, countryName: rent.countryName, cost: 6.5, status: 'active', code: null, smsText: null, codes: [], createdAt: rent.createdAt, updatedAt: rent.createdAt, endDate: rent.endDate, operator: 'any', rentHours: rent.rentHours }, ...heroSmsHistory];
      return rent;
    }
    if (action === 'listRents') return { items: heroSmsRents };
    if (action === 'getRentStatus') {
      return { id: data.id, status: 'active', quantity: 1, messages: [{ id: 'rm1', phoneFrom: 'OpenAI', service: 'dr', text: 'Code 918273', date: '2026-12-02 12:15:00', extractedCode: '918273' }] };
    }
    if (action === 'continueRentInfo') return { id: data.id, hours: data.hours, price: 3.25, currency: 'USD' };
    if (action === 'continueRentNumber') {
      heroSmsRents = heroSmsRents.map(r => r.id === data.id ? { ...r, endDate: '2026-12-04 12:00:00' } : r);
      return { id: data.id, phone: '12025550888', endDate: '2026-12-04 12:00:00' };
    }
    if (action === 'setRentStatus') {
      heroSmsRents = heroSmsRents.filter(r => r.id !== data.id);
      heroSmsHistory = heroSmsHistory.map(h => h.id === data.id ? { ...h, status: data.status === 2 ? 'canceled' : 'finished' } : h);
      return { id: data.id, status: data.status === 2 ? 'canceled' : 'finished' };
    }
    if (action === 'getHistory') return { items: heroSmsHistory, remoteWarning: null };
    if (action === 'clearHistory') { heroSmsHistory = []; return { items: [] }; }
    return null;
  },
  previewConfigurationImport: async () => ({ clients: [], items: [] }),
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
const bundle = await esbuild.build({
  stdin: {
    contents: "export { ToolsPage } from './src/renderer/edition/tools/ToolsPage'; export { ConfirmDialogProvider } from './src/renderer/components/ui/confirm-dialog';",
    resolveDir: rootPath,
    loader: 'ts',
  },
  bundle: true, platform: 'node', format: 'cjs', write: false,
  external: ['react', 'react/*', 'react-dom', 'react-dom/*'],
  plugins: [{ name: 'isolated-bridge', setup(build) {
    const mocks = {
      '@/bridge/store': "import {useSyncExternalStore} from 'react';export function useBridge(){const f=globalThis.__toolsFixture;return useSyncExternalStore(f.subscribe,f.snapshot,f.snapshot)}",
      '@/bridge/api': 'export const isDesktop=()=>true;export const getApi=()=>globalThis.__toolsFixture?.snapshot()?.api ?? {};',
      '@/lib/toast': 'export const showToast=(...args)=>globalThis.__toolsFixture.toast(...args);export const showErrorToast=showToast;export const openDiagnosticFeedback=(detail)=>window.dispatchEvent(new CustomEvent("xwxdeck:open-feedback",{detail}));export const openConfiguration=(trigger,tab)=>window.dispatchEvent(new CustomEvent("xwxdeck:open-configuration",{detail:{trigger,tab}}));',
    };
    build.onResolve({ filter: /^@\/(bridge\/(store|api)|lib\/toast)$/ }, args => ({ path: args.path, namespace: 'fixture' }));
    build.onLoad({ filter: /.*/, namespace: 'fixture' }, args => ({ contents: mocks[args.path], loader: 'js' }));
  } }],
});
const compiled = { exports: {} };
new Function('require', 'module', 'exports', bundle.outputFiles[0].text)(createRequire(resolve(rootPath, 'package.json')), compiled, compiled.exports);
const { ToolsPage, ConfirmDialogProvider } = compiled.exports, container = document.getElementById('root'), root = createRoot(container);
const renderTools = () => React.createElement(ConfirmDialogProvider, null, React.createElement(ToolsPage, { active: true }));
const pass = name => { checks.push(name); console.log('PASS ' + name); };
const element = selector => { const value = container.querySelector(selector); assert.ok(value, selector); return value; };
const drop = paths => window.dispatchEvent(new CustomEvent('xwxdeck:excel-native-drop', { detail: paths }));
const preview = index => container.querySelectorAll('.excel-file-actions button:first-child')[index];
const finish = (job, canceled = false) => job.resolve({ canceled, results: canceled ? [] : job.input.paths.map(inputPath => ({ inputPath, ok: true, outputPath: inputPath + '.md', warnings: [] })) });
try {
  document.documentElement.dataset.platform = 'win32';
  await act(async () => { root.render(renderTools()); });
  assert.ok([...container.querySelectorAll('.tp-home .tp-card')].some(node => node.textContent.includes('真机调试')));
  assert.equal(deviceCalls.length, 0);
  await act(async () => { [...container.querySelectorAll('.tp-home .tp-card')].find(b => b.textContent.includes('真机调试')).click(); });
  const winIos = [...container.querySelectorAll('.tp-option')].find(b => b.textContent.includes('iPhone'));
  assert.ok(winIos && !winIos.disabled);
  const winButton = label => [...document.querySelectorAll('button')].find(node => node.textContent.trim() === label);
  failIosStart = '连接 iPhone 需要 Apple 的驱动。请从 Microsoft Store 安装「Apple 设备」（或安装 iTunes），然后重新插上手机。';
  await act(async () => { winIos.click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.ok(winButton('下载「Apple 设备」'), 'missing Apple driver shows direct Apple Devices download button');
  assert.ok(winButton('下载 iTunes'), 'missing Apple driver shows direct iTunes download button');
  assert.ok(winButton('重试'));
  await act(async () => { winButton('下载「Apple 设备」').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(devicePayloads.at(-1), { action: 'openAppleDriver', data: { kind: 'apple-devices' } });
  await act(async () => { winButton('下载 iTunes').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(devicePayloads.at(-1), { action: 'openAppleDriver', data: { kind: 'itunes' } });
  failIosStart = '';
  usbList = [
    { ...phone, id: 'win-ios18', name: '测试 iPhone 18', os: '18.6', setup: 'no_disk_image' },
    { ...phone, id: 'win-ios15', name: '旧版 iPhone 15', os: '15.4.1', setup: 'no_disk_image' },
    { ...phone, id: 'win-ios14', name: '过旧 iPhone 14', os: '14.8', setup: 'update' },
  ];
  nativeSetup = 'no_disk_image';
  await act(async () => { winButton('重试').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.deepEqual(
    [...container.querySelectorAll('.tp-steps li')].map(li => li.querySelector('h2, .tp-step-name').textContent),
    ['连接设备', '信任这台电脑', '开启开发者模式', '准备开发者磁盘映像'],
    'Windows iOS 17.4-26 shows a 4-step guide without a phone app',
  );
  assert.equal(element('.tp-steps li[data-state="now"]').dataset.busy, undefined, 'Windows disk image step waits for user choice without spinning');
  assert.ok(winButton('选择本机文件夹'));
  assert.ok(winButton('下载并挂载'));
  nativeSetup = 'ready';
  globalThis.__xwxDeviceTimeouts = { stallMs: 80 };
  await act(async () => { winButton('下载并挂载').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.doesNotMatch(container.textContent, /XwX Phone/, 'Windows iOS 18 never asks for the phone app');
  assert.equal(winButton('安装'), undefined);
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 140)); });
  assert.match(element('.tp-screen-note').textContent, /未收到手机画面/, 'Windows stalled stream explains missing picture concisely');
  assert.equal(container.querySelector('.tp-screen-note .tp-screen-detail'), null, 'phone screen overlay stays free of small detail subtext');
  assert.equal(container.querySelector('.tp-diag'), null, 'no redundant diagnostic box clutters the right panel');
  assert.match(element('.tp-log').textContent, /未收到手机画面/, 'stalled picture logs clear explanation in operation log');
  assert.ok(winButton('重新连接'), 'Windows stalled stream shows single primary reconnect action');
  assert.equal(winButton('重启手机'), undefined, 'reboot phone entry is removed');
  delete globalThis.__xwxDeviceTimeouts;
  await act(async () => { winButton('重新连接').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.tp-screen-note').textContent, /正在读取画面/, 'clicking reconnect on Windows immediately restarts the stream');
  await act(async () => { element('.tp-back').click(); });
  // Windows iOS 15.0-17.3: mounts DDI and installs XwX Phone (iOS 15 omits Developer Mode step).
  nativeSetup = 'no_disk_image';
  await act(async () => {
    [...container.querySelectorAll('.tp-known-row')].find(row => row.textContent.includes('旧版 iPhone 15')).click();
    await new Promise(resolve => setTimeout(resolve, 10));
  });
  assert.deepEqual(
    [...container.querySelectorAll('.tp-steps li')].map(li => li.querySelector('h2, .tp-step-name').textContent),
    ['连接设备', '信任这台电脑', '准备开发者磁盘映像', '安装 XwX Phone'],
    'Windows iOS 15.x omits Developer Mode and includes disk image + XwX Phone install steps',
  );
  nativeSetup = 'install_helper';
  await act(async () => { winButton('下载并挂载').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.match(element('.tp-steps li[data-state="now"]').textContent, /安装 XwX Phone/);
  assert.ok(winButton('安装'));
  await act(async () => { element('.tp-back').click(); });
  nativeSetup = 'update';
  await act(async () => {
    [...container.querySelectorAll('.tp-known-row')].find(row => row.textContent.includes('过旧 iPhone 14')).click();
    await new Promise(resolve => setTimeout(resolve, 10));
  });
  assert.match(element('.tp-step-hint').textContent, /iOS 14\.8.*15\.0/);
  assert.ok(winButton('重新检测'));
  assert.ok(winButton('返回设备列表'));
  await act(async () => { winButton('返回设备列表').click(); });
  assert.equal(element('.tp-root').dataset.view, 'choose');
  usbList = null;
  nativeSetup = 'developer_mode';
  await act(async () => { element('.tp-back').click(); });
  pass('Windows tools supports direct Apple driver downloads, 4-step flow without a phone app for iOS 17.4-26, legacy DDI + XwX Phone flow for iOS 15.0-17.3, and version guidance below 15.0');

  await act(async () => { root.render(null); });
  deviceCalls.length = 0;
  document.documentElement.dataset.platform = 'darwin';
  await act(async () => { root.render(renderTools()); });
  assert.equal(deviceCalls.length, 0);
  assert.equal(heroSmsCalls.length, 0);
  assert.deepEqual([...container.querySelectorAll('.tp-home .tp-card')].map(node => node.textContent), ['文档转 Markdown', '真机调试', 'HeroSMS']);
  assert.ok(container.querySelector('#tool-panel-excel').closest('[hidden]'));
  const entry = [...container.querySelectorAll('.tp-card')].find(button => button.textContent.includes('真机调试'));
  assert.ok(entry);
  await act(async () => { entry.click(); });
  assert.equal(deviceCalls.includes('start'), false);
  assert.equal(container.querySelector('.tp-choose h2'), null);
  const ios = [...container.querySelectorAll('.tp-option')].find(button => button.textContent.includes('iPhone'));
  const android = [...container.querySelectorAll('.tp-option')].find(button => button.textContent.includes('Android'));
  const harmony = [...container.querySelectorAll('.tp-option')].find(button => button.textContent.includes('鸿蒙'));
  assert.ok(android && !android.disabled, 'Android workbench entry is selectable');
  assert.ok(harmony && !harmony.disabled, 'HarmonyOS workbench entry is selectable');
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
  // 安装期间原按钮保持相同尺寸与配色，只换成忙碌文案；状态圆点承担进度图标。
  installReply = deferred();
  const installButton = button('安装');
  await act(async () => { installButton.click(); });
  assert.equal(installButton.textContent.trim(), '正在安装');
  assert.equal(installButton.getAttribute('aria-busy'), 'true');
  assert.equal(installButton.dataset.reserveLabel, '正在安装', 'idle and busy labels share one reserved width');
  assert.equal(installButton.querySelector('svg'), null, 'the step dot carries the spinner, not the button');
  assert.ok(element('.tp-steps li[data-state="now"] .dot svg'));
  await act(async () => { installButton.click(); });
  assert.equal(deviceCalls.filter(op => op === 'installHelper').length, 1, 'a busy install cannot start twice');
  nativeSetup = 'install_helper';
  await act(async () => { installReply.reject(new Error('XwX Phone 安装失败：测试')); installReply = null; await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.match(element('[role="alert"]').textContent, /安装失败/);
  deviceCalls.splice(0, deviceCalls.length, ...deviceCalls.filter(op => op !== 'installHelper'));
  assert.ok(button('安装'));
  await act(async () => { button('跳过').click(); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.ok(button('重试安装'), 'a failed install keeps its real reason and offers retry after skipping');
  assert.equal(deviceCalls.includes('installHelper'), false);
  await act(async () => { button('重试安装').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.equal(deviceCalls.filter(op => op === 'installHelper').length, 1);
  assert.equal(element('.tp-root').dataset.view, 'live', 'resumed install and refused launch stay inside the workbench instead of returning to first-time pairing');
  assert.match(element('[role="alert"]').textContent, /VPN 与设备管理/);
  assert.ok(button('重试启动')); assert.equal(button('重启手机'), undefined, 'refused launch offers retry only'); assert.equal(button('跳过'), undefined);
  assert.equal(deviceCalls.includes('startHelper'), false);
  await act(async () => { button('重试启动').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  failLaunch = false;
  await act(async () => { button('重试启动').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.equal(button('重试启动'), undefined);
  // 1) 默认开启「自动更新」时，发现新版助手直接进工作台并自动更新，不再退回配对步骤。
  await act(async () => { element('.tp-back').click(); });
  nativeSetup = 'update_helper';
  failInstall = false;
  bridge.patch({ runtime: { automaticUpdates: true } });
  const beforeAuto = deviceCalls.filter(op => op === 'installHelper').length;
  await act(async () => { element('.tp-known-row').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live', 'auto-update opens the workbench directly');
  assert.equal(deviceCalls.filter(op => op === 'installHelper').length, beforeAuto + 1, 'auto-update runs installHelper automatically when enabled');
  assert.equal(container.querySelector('.tp-update-banner'), null);
  // 2) 关闭「自动更新」时，普通新版助手不阻断使用，在画面上方提示更新并允许稍后从更多菜单更新。
  await act(async () => { element('.tp-back').click(); });
  nativeSetup = 'update_helper';
  bridge.patch({ runtime: { automaticUpdates: false } });
  await act(async () => { element('.tp-known-row').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live', 'manual helper update opens the workbench directly without re-entering the pairing checklist');
  assert.match(element('.tp-update-banner').textContent, /发现新版 XwX Phone.*立即更新/);
  await act(async () => { element('button[aria-label="稍后更新"]').click(); });
  assert.equal(container.querySelector('.tp-update-banner'), null, 'dismissing update banner lets user keep using the phone');
  await act(async () => { element('button[aria-label="更多"]').click(); });
  assert.ok(button('更新 XwX Phone'), 'More menu keeps the helper update action after dismissing the banner');
  await act(async () => { button('更新 XwX Phone').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.equal(container.querySelector('.tp-update-banner'), null);
  // 3) 低于最低兼容版本（update_helper_required）在工作台内要求更新，无跳过按钮，失败也不能继续用旧版。
  await act(async () => { element('.tp-back').click(); });
  nativeSetup = 'update_helper_required';
  failInstall = 'download';
  await act(async () => { element('.tp-known-row').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.match(element('.tp-screen-note').textContent, /需要更新 XwX Phone/);
  assert.ok(button('立即更新'));
  assert.equal(button('稍后更新'), undefined);
  await act(async () => { button('立即更新').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(button('重试更新'));
  assert.equal(button('继续使用当前版本'), undefined, 'required update cannot continue with incompatible helper');
  failInstall = false;
  await act(async () => { button('重试更新').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(button('重试更新'), undefined);
  bridge.patch({ runtime: { automaticUpdates: true } });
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
  // 接入客户端：主视图只展示已接入与已管理的客户端，其他本机客户端与手动配置通过渐进式子视图按需展开，批量应用且保留真实失败原因与重试入口。
  bridge.patch({ modelClients: ['codex', 'claude'] });
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  const linkRows = () => [...document.querySelectorAll('.tp-links li')].map(row => [row.querySelector('b').textContent, row.querySelector('[role="switch"]').getAttribute('aria-checked')]);
  const linkSwitch = label => [...document.querySelectorAll('.tp-links li')].find(row => row.textContent.includes(label)).querySelector('[role="switch"]');
  assert.deepEqual(linkRows(), [['ChatGPT 与 Codex', 'false'], ['Claude Code', 'true']]);
  assert.equal(document.querySelectorAll('.tp-links small').length, 0, 'clean rows stay icon, name and micro switch without noise');
  assert.equal(linkRows().some(([label]) => label === 'Cursor' || label === 'Gemini CLI'), false, 'unmanaged and undetected clients stay out of main view');

  // 进入「其他客户端」子视图：展示本机检测到的未关联客户端，按需展开未检测到项，点击不原地跳走。
  await act(async () => { button('其他客户端').click(); });
  assert.deepEqual(linkRows(), [['Cursor', 'false']]);
  await act(async () => { button('显示未检测到').click(); });
  assert.deepEqual(linkRows(), [['Cursor', 'false'], ['Gemini CLI', 'false']]);
  await act(async () => { linkSwitch('Cursor').click(); });
  assert.equal(linkSwitch('Cursor').getAttribute('aria-checked'), 'true', 'toggling in discover stays in place');
  await act(async () => { document.querySelector('button[aria-label="返回"]').click(); });
  assert.deepEqual(linkRows(), [['ChatGPT 与 Codex', 'false'], ['Claude Code', 'true'], ['Cursor', 'true']]);

  // 批量应用：成功项不回滚，失败项保留真实原因并切换主按钮为「重试失败项」。
  await act(async () => { linkSwitch('ChatGPT').click(); });
  await act(async () => { linkSwitch('Claude Code').click(); });
  await act(async () => { button('应用').click(); await new Promise(resolve => setTimeout(resolve, 15)); });
  assert.deepEqual(linkCalls.slice(-3), [
    { client: 'cursor', platform: 'ios', device: 'p1', linked: true },
    { client: 'codex', platform: 'ios', device: 'p1', linked: true },
    { client: 'claude-code', platform: 'ios', device: 'p1', linked: false },
  ]);
  assert.deepEqual(linkRows(), [['ChatGPT 与 Codex', 'true'], ['Claude Code', 'false'], ['Cursor', 'false']]);
  assert.match(linkSwitch('ChatGPT').closest('li').textContent, /新开会话后生效/);
  assert.match(element('.tp-log').textContent, /已接入 ChatGPT 与 Codex/);
  assert.match(element('.tp-log').textContent, /已从 Claude Code 移除/);
  assert.match(document.querySelector('.tp-links small[data-failed="true"]').textContent, /原文件未修改/, 'a failed write keeps its real reason on the row');
  cursorFail = false;
  await act(async () => { button('重试失败项').click(); await new Promise(resolve => setTimeout(resolve, 15)); });
  assert.equal(linkSwitch('Cursor').getAttribute('aria-checked'), 'true', 'retrying failed items succeeds directly');
  assert.equal(document.querySelector('.tp-links small[data-failed="true"]'), null);
  assert.match(element('.tp-log').textContent, /已接入 Cursor/);

  // 手动配置子视图：标准配置片段可查看，选择自定义配置文件后直接接入并回到主视图。
  await act(async () => { button('其他客户端').click(); });
  await act(async () => { button('手动配置').click(); });
  assert.match(document.querySelector('.cd-manual-pre')?.textContent || '', /xwx-phone/);
  await act(async () => { document.querySelector('button[aria-label="选择配置文件"]').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  await act(async () => { button('添加').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.equal(linkRows().some(([label, checked]) => label === 'my-ide/mcp.json' && checked === 'true'), true);

  await act(async () => { document.querySelector('.tp-sheet-close').click(); });
  assert.equal(document.querySelector('.tp-links'), null);
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.ok(document.querySelector('.tp-links'));
  await act(async () => { document.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
  assert.equal(document.querySelector('.tp-links'), null, 'Escape closes the client links dialog');
  noClients = true;
  const opened = [];
  const onOpen = event => opened.push(event.detail.tab);
  window.addEventListener('xwxdeck:open-configuration', onOpen);
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  assert.match(document.querySelector('.tp-links-empty')?.textContent || '', /本机未找到支持的客户端/);
  await act(async () => { button('导入配置').click(); });
  assert.deepEqual(opened, ['import'], 'the empty state opens configuration import directly');
  assert.equal(document.querySelector('.tp-links'), null, 'the client links dialog closes before import opens');
  window.removeEventListener('xwxdeck:open-configuration', onOpen);
  noClients = false;
  pass('client distribution dialog supports progressive discovery, manual config files, batch apply without rollback, and direct failure retry');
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
  assert.match(element('.tp-screen-note').textContent, /未收到手机画面/);
  assert.ok(button('重新连接'));
  assert.equal(button('重启手机'), undefined, 'macOS stalled picture offers reconnect only');
  assert.equal(document.querySelector('.tp-screen-actions .tp-screen-link'), null, 'stalled picture keeps a single primary action');
  const firstSocket = frameSockets.at(-1);
  const initialSessions = deviceCalls.filter(call => call === 'connect' || call === 'disconnect');
  await act(async () => { element('.tp-back[aria-label="返回真机调试"]').click(); });
  assert.equal(element('.tp-root').dataset.view, 'choose');
  assert.equal(firstSocket.closed, undefined, 'Back keeps the iPhone picture socket open');
  assert.deepEqual(deviceCalls.filter(call => call === 'connect' || call === 'disconnect'), initialSessions);
  await act(async () => { element('.tp-known-row').click(); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.equal(frameSockets.at(-1), firstSocket, 'Reopening the same device reuses the socket');
  // 手机上删除 XwX Phone 后画面中断：自动检测回退到「安装 XwX Phone」引导，不再锁死在黑屏。
  nativeSetup = 'install_helper';
  await act(async () => {
    firstSocket.onmessage({ data: '手机画面连接已关闭' });
    firstSocket.close();
    await new Promise(resolve => setTimeout(resolve, 40));
  });
  assert.equal(element('.tp-root').dataset.view, 'guide', 'uninstalling XwX Phone on the phone leaves the dead live view');
  assert.match(element('.tp-steps li[data-state="now"]').textContent, /安装 XwX Phone/);
  assert.ok(button('安装'));
  await act(async () => { button('安装').click(); await new Promise(resolve => setTimeout(resolve, 40)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  await act(async () => {
    if (button('重试启动')) button('重试启动').click();
    await new Promise(resolve => setTimeout(resolve, 40));
  });
  assert.equal(element('.tp-root').dataset.view, 'live');
  const resumedSocket = frameSockets.at(-1);
  await act(async () => {
    resumedSocket.onmessage({ data: JSON.stringify({ retryable: true, reason: '测试无线掉线' }) });
    resumedSocket.close();
    await new Promise(resolve => setTimeout(resolve, 1850));
  });
  assert.match(frameSockets.at(-1).url, /&resume=1$/, 'A transient transport interruption resumes without reopening the phone session');
  pass('the device list retains the active session, uninstalling XwX Phone recovers to install guide, and wireless recovery reuses it');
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
  assert.equal(element('.tp-phone').dataset.shape, 'bar');
  assert.equal(element('.tp-phone').dataset.form, 'iphone-modern');
  assert.ok(element('.tp-phone').style.getPropertyValue('--tp-aspect'), 'live phone frame exposes --tp-aspect');
  assert.equal(container.querySelectorAll('.tp-resize-handle').length, 7, 'phone outer border exposes drag-to-resize handles');
  // 拖拽外框右下角手柄缩放，释放后持久化比例，双击还原默认适应窗口。
  const seHandle = element('.tp-resize-handle[data-handle="se"]');
  const initialPhoneWidth = parseFloat(element('.tp-phone').style.width);
  await act(async () => {
    seHandle.dispatchEvent(new dom.window.MouseEvent('pointerdown', { bubbles: true, button: 0, clientX: 200, clientY: 400 }));
    seHandle.dispatchEvent(new dom.window.MouseEvent('pointermove', { bubbles: true, clientX: 260, clientY: 520 }));
  });
  assert.ok(parseFloat(element('.tp-phone').style.width) > initialPhoneWidth, 'dragging SE handle outward enlarges the phone frame');
  assert.ok(container.querySelector('.tp-resize-readout'), 'transient scale readout appears only while dragging');
  await act(async () => {
    seHandle.dispatchEvent(new dom.window.MouseEvent('pointerup', { bubbles: true, clientX: 260, clientY: 520 }));
  });
  assert.equal(container.querySelector('.tp-resize-readout'), null, 'transient scale readout disappears on pointer release');
  assert.ok(Number(localStorage.getItem('xwxdeck.deviceStageScale.v1')) > 1, 'dragged scale persists in localStorage');
  await act(async () => {
    seHandle.dispatchEvent(new dom.window.MouseEvent('dblclick', { bubbles: true }));
  });
  assert.equal(localStorage.getItem('xwxdeck.deviceStageScale.v1'), null, 'double-clicking resize handle resets to Fit');
  // 日志栏可折叠并记忆；展开后恢复。
  await act(async () => { element('button[aria-label="收起操作日志"]').click(); });
  assert.equal(container.querySelector('.tp-log'), null, 'collapsing sidebar hides operation log');
  assert.equal(element('.tp-device').dataset.logCollapsed, 'true');
  assert.equal(localStorage.getItem('xwxdeck.deviceLogCollapsed.v1'), '1');
  await act(async () => { element('button[aria-label="展开操作日志"]').click(); });
  assert.ok(element('.tp-log'), 'expanding sidebar restores operation log');
  assert.equal(localStorage.getItem('xwxdeck.deviceLogCollapsed.v1'), null);
  // 独立悬浮窗：弹出后主窗交出画面流并同步悬浮窗操作日志，关闭后自动恢复。
  await act(async () => { element('button[aria-label="独立悬浮窗"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(devicePayloads.some(p => p.action === 'openFloat'), 'opening float sends openFloat RPC');
  assert.match(element('.tp-screen-note').textContent, /已在独立悬浮窗中显示/);
  assert.ok(button('切到悬浮窗'));
  assert.ok(button('收回到主窗口'));
  await act(async () => {
    deviceEvent?.({ kind: 'floatAction', device: 'p1', action: { op: 'home' }, receipt: { ok: true, action: {} } });
  });
  assert.match(element('.tp-log').textContent, /返回主屏幕/, 'actions executed inside floating window sync into main log');
  await act(async () => { button('收回到主窗口').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(devicePayloads.some(p => p.action === 'closeFloat'), 'docking float sends closeFloat RPC');
  assert.doesNotMatch(element('.tp-screen-note').textContent, /已在独立悬浮窗中显示/);
  let items = await openSwitcher();
  assert.deepEqual(items.map(item => item.querySelector('b').textContent), ['测试 iPhone', '第二台 iPhone', '配对新的 iPhone / iPad', '连接新的 Android 设备', '连接新的鸿蒙设备']);
  assert.equal(document.querySelector('.tp-switch-sep'), null, 'device switcher popup stays free of divider lines');
  assert.equal(container.querySelector('.tp-rename-trigger'), null, 'header does not add extra rename button');
  await act(async () => { items[1].click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.tp-switch').textContent, /第二台 iPhone/);
  const lastDisconnect = devicePayloads.findLastIndex(call => call.action === 'disconnect');
  const newConnect = devicePayloads.findLastIndex(call => call.action === 'connect' && call.data.device === 'p2');
  assert.deepEqual(devicePayloads[lastDisconnect].data, { session: 'session-p1' });
  assert.ok(newConnect > lastDisconnect, 'release the previous session before switching phones');
  // 自动断开：窗口隐藏超时自动暂停并在回到窗口时无感恢复；AI 操作期间不中断；前台无操作超时进入休眠并支持一键重连。
  globalThis.__xwxDeviceTimeouts = { hiddenMs: 80, idleMs: 5000 };
  const setHidden = (hidden) => {
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: hidden ? 'hidden' : 'visible' });
    document.dispatchEvent(new dom.window.Event('visibilitychange'));
  };
  await act(async () => { setHidden(true); });
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 140)); });
  assert.match(element('.tp-screen-note').textContent, /窗口已隐藏，已暂停连接/, 'hiding window pauses live connection after grace period');
  assert.match(element('.tp-log').textContent, /窗口已隐藏，暂停设备连接/);
  await act(async () => { setHidden(false); });
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.tp-screen-note').textContent, /正在读取画面/, 'returning to window resumes connection automatically');
  // AI 正在操作时隐藏窗口不会打断连接。
  agentTask = { device: 'p2', agent: 'Codex', title: '执行回归', state: 'working', generation: 'g2' };
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 1100)); });
  await act(async () => { setHidden(true); });
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 140)); });
  assert.doesNotMatch(element('.tp-screen-note').textContent, /已暂停连接/, 'active AI task prevents hidden auto-pause');
  agentTask = null;
  globalThis.__xwxDeviceTimeouts = { hiddenMs: 80, idleMs: 120 };
  await act(async () => { setHidden(false); });
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 1150)); });
  // 前台长时间无操作进入休眠，点击「重新连接」恢复。
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 180)); });
  assert.match(element('.tp-screen-note').textContent, /长时间未操作，已暂停连接/, 'foreground inactivity enters idle pause');
  assert.ok(button('重新连接'), 'idle pause offers direct reconnect button');
  delete globalThis.__xwxDeviceTimeouts;
  await act(async () => { button('重新连接').click(); });
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.tp-screen-note').textContent, /正在读取画面/, 'clicking reconnect resumes from idle pause');
  pass('auto-disconnect pauses on hidden or idle without disrupting active AI tasks and resumes cleanly');
  items = await openSwitcher();
  await act(async () => { items.find(item => item.textContent.includes('配对新的 iPhone')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  assert.match(element('.tp-switch').textContent, /配对新设备/);
  assert.match(element('.tp-guide').textContent, /用 USB 数据线连接并解锁设备/);
  await act(async () => { button('无线配对').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.tp-guide').textContent, /27 及以上.*无需同一 Apple 账号.*配对附近的设备.*开发者模式.*输入电脑显示的配对码/);
  assert.equal(container.querySelector('.tp-steps .tp-pair-help'), null, 'troubleshooting card sits outside the step timeline');
  assert.ok(container.querySelector('.tp-guide > .tp-pair-help.tp-guide-foot'), 'troubleshooting card renders below the step timeline');
  const beforeWireless = deviceCalls.length;
  await act(async () => { button('打开 Device Hub').click(); });
  assert.ok(deviceCalls.slice(beforeWireless).includes('openDeviceHub'));
  assert.match(element('.tp-guide').textContent, /正在等待无线配对完成.*开发者模式/);
  const wireless = { ...second, name: '第二台 iPhone 已无线配对', os: '27.2.1', connection: 'wifi', state: 'needs_setup', setup: 'developer_mode' };
  usbList = [{ ...phone, state: 'online', setup: '' }, wireless];
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  assert.match(element('.tp-switch').textContent, /第二台 iPhone 已无线配对/);
  pass('wireless pairing opens Device Hub and accepts a phone that moves from USB to the network with the same device ID');
  // Android 无线配对、连接重试、接入客户端与 AI 询问，以及离线无线设备重连。
  items = await openSwitcher();
  await act(async () => { items.find(item => item.textContent.includes('连接新的 Android 设备')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  await act(async () => { button('无线调试').click(); });
  assert.match(element('.tp-pair-help summary').textContent, /找不到「无线调试」/);
  assert.match(element('.tp-pair-help').textContent, /小米.*OPPO.*vivo.*华为.*三星.*Pixel/);
  assert.equal(element('.tp-pair-help').open, false, 'wireless debugging guide starts collapsed');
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
  await act(async () => { qrWaits[3].resolve({ id: 'android:and1', devices: [{ id: 'android:and1', platform: 'android', name: 'REDMI Note 15', model: '25098RA98C', os: '16', connection: 'wifi', endpoint: '198.51.100.23:41567', state: 'online', setup: '' }], relay: 'ws://127.0.0.1:2/ws?k=and', mcp: { command: '/x/XwX Deck' } }); await new Promise(resolve => setTimeout(resolve, 20)); });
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
  await act(async () => { setInput('input[aria-label="配对地址"]', '198.51.100.23:38912'); setInput('input[aria-label="6 位配对码"]', '123456'); });
  await act(async () => { button('配对').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('[role="alert"]').textContent, /配对码错误/);
  assert.equal(element('input[aria-label="配对地址"]').value, '198.51.100.23:38912', 'failed pair preserves user input');
  failPair = false;
  await act(async () => { button('配对').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('input[aria-label="连接地址"]').value, '198.51.100.23:', 'successful pair pre-fills host for connection');
  await act(async () => { setInput('input[aria-label="连接地址"]', '198.51.100.23:41567'); });
  await act(async () => { button('连接设备').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('[role="alert"]').textContent, /连接被拒绝/);
  failConnect = false;
  await act(async () => { button('连接设备').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.match(element('.tp-switch').textContent, /REDMI Note 15/);
  assert.match(element('.tp-head-sub').textContent, /无线.*Android 16/);
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { linkSwitch('Claude Code').click(); });
  await act(async () => { button('应用').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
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
  assert.equal(element('input[aria-label="连接地址"]').value, '198.51.100.23:41567');
  assert.ok(button('重新连接'));
  assert.equal(button('移除设备'), undefined);
  // 返回「真机调试」首页后通过设备行的更多菜单重命名并移除已配对设备；再点返回回到「工具」首页。
  await act(async () => { element('.tp-back').click(); });
  assert.equal(element('.tp-root').dataset.view, 'choose');
  assert.equal(container.querySelector('.tp-wifi-retention'), null, 'device list avoids static bottom retention copy');
  const nowSec = Math.floor(Date.now() / 1000);
  usbList = [
    ...usbList,
    { id: 'ios-expiring', platform: 'ios', name: '即将过期 iPhone', model: 'iPhone 16', os: '26.2', connection: 'wifi', endpoint: '10.0.0.8', state: 'online', setup: '', wirelessExpiresAt: nowSec + 2 * 3600 },
    { id: 'android:expired-one', platform: 'android', name: '已过期 Android', model: 'Pixel 9', os: '16', connection: 'wifi', endpoint: '', state: 'expired', setup: '', wirelessExpiresAt: nowSec - 3600 },
  ];
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  const warnSignal = container.querySelector('[data-device-id="ios-expiring"] .tp-known-signal[data-expiry="warning"]');
  const expiredSignal = container.querySelector('[data-device-id="android:expired-one"] .tp-known-signal[data-expiry="expired"]');
  assert.ok(warnSignal?.querySelector('.tp-expiry-ring'), 'wireless device within 4h of expiry communicates remaining time with a countdown ring around the Wi-Fi icon');
  assert.ok(expiredSignal?.querySelector('.tp-signal-expired'), 'expired wireless device communicates severed wireless pairing with a crossed-out Wi-Fi icon');
  assert.equal(container.querySelector('.tp-wifi-badge'), null, 'status never uses capsule pill badges');
  assert.equal(container.querySelector('.tp-wifi-status'), null, 'device rows convey wireless expiry through native signal iconography rather than extra status words');
  await act(async () => {
    warnSignal.dispatchEvent(new dom.window.FocusEvent('focus', { bubbles: true }));
    warnSignal.focus();
    await new Promise(resolve => setTimeout(resolve, 200));
  });
  assert.match(document.querySelector('[role="tooltip"]')?.textContent || '', /24 小时未连接将自动移除/, 'hover/focus on status pill reveals full 24-hour expiry explanation');
  await act(async () => { container.querySelector('[data-device-id="android:expired-one"] .tp-known-row').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'guide', 'clicking expired wireless device opens re-pairing guide');
  await act(async () => { element('.tp-back').click(); });
  usbList = usbList.filter(d => d.id !== 'ios-expiring' && d.id !== 'android:expired-one');
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  await act(async () => { element('[aria-label="REDMI Note 15 的更多操作"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { document.querySelector('.tp-rename-item').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    const inp = document.querySelector('.tp-rename-input');
    Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value').set.call(inp, '办公 Android 机');
    inp.dispatchEvent(new dom.window.Event('input', { bubbles: true }));
  });
  await act(async () => {
    [...document.querySelectorAll('.tp-rename-sheet button')].find(b => b.textContent.trim() === '保存').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.ok(container.textContent.includes('办公 Android 机'), 'device list reflects renamed device');
  assert.equal(JSON.parse(localStorage.getItem('xwxdeck.deviceNames.v1') || '{}')['android:and1'], '办公 Android 机');
  await act(async () => { element('[aria-label="办公 Android 机 的更多操作"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { document.querySelector('.tp-rename-item').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    [...document.querySelectorAll('.tp-rename-sheet button')].find(b => b.textContent.trim() === '恢复默认').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(JSON.parse(localStorage.getItem('xwxdeck.deviceNames.v1') || '{}')['android:and1'], undefined, 'reset restores default device name');
  await act(async () => { element('[aria-label="REDMI Note 15 的更多操作"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { document.querySelector('.tp-rename-item').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    const inp = document.querySelector('.tp-rename-input');
    Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value').set.call(inp, '办公 Android 机');
    inp.dispatchEvent(new dom.window.Event('input', { bubbles: true }));
  });
  await act(async () => {
    [...document.querySelectorAll('.tp-rename-sheet button')].find(b => b.textContent.trim() === '保存').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  await act(async () => { element('[aria-label="办公 Android 机 的更多操作"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { document.querySelector('.tp-remove-item').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(container.textContent.includes('办公 Android 机'), false);
  assert.equal(JSON.parse(localStorage.getItem('xwxdeck.deviceNames.v1') || '{}')['android:and1'], undefined, 'removing device clears custom name');
  assert.equal(element('.tp-root').dataset.view, 'choose');
  await act(async () => { element('.tp-back').click(); });
  assert.ok(container.querySelector('.tp-card'), 'Back on the device console hub returns to the tools overview');
  pass('Android wireless pairing, retry, client linking, AI ask and offline reconnect work end to end');
  await act(async () => { [...container.querySelectorAll('.tp-card')].find(node => node.textContent.includes('真机调试')).click(); });
  await act(async () => { element('[aria-label="第二台 iPhone 已无线配对 的更多操作"]').click(); });
  const blockedRefresh = deferred();
  deviceRefreshBlocked = blockedRefresh;
  await act(async () => { document.querySelector('.tp-remove-item').click(); });
  assert.equal(container.textContent.includes('第二台 iPhone 已无线配对'), false);
  assert.equal(element('[aria-label="测试 iPhone 的更多操作"]').disabled, false);
  deviceRefreshBlocked = undefined;
  await act(async () => { blockedRefresh.resolve(usbList); });
  await act(async () => { element('.tp-back').click(); });
  pass('iPhone removal updates the visible list and releases the controls before the next device scan');

  // 鸿蒙真机调试（新版 HarmonyOS 5/6/7 HDC 授权重试、无线连接、客户端接入，以及旧版 HarmonyOS 2/3/4 ADB 识别）。
  await act(async () => { [...container.querySelectorAll('.tp-home .tp-card')].find(b => b.textContent.includes('真机调试')).click(); });
  const hmosDenied = { id: 'harmony:MJE0223A28001647', platform: 'harmony', osFamily: 'harmony', name: 'HUAWEI Mate 60', model: 'BRA-AL00', os: '7.0.0', connection: 'usb', state: 'unauthorized', setup: 'harmony_usb_denied' };
  const hmosLegacy = { id: 'android:HW420', platform: 'android', osFamily: 'harmony', harmonyOs: '4.2.0', name: 'HUAWEI Mate 40 Pro', model: 'NOH-AN00', os: '12', connection: 'usb', state: 'online', setup: '' };
  usbList = [hmosDenied, hmosLegacy];
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 4100)); });
  assert.match(element('[data-device-id="android:HW420"]').textContent, /HarmonyOS 4\.2\.0/, 'legacy HarmonyOS ADB device displays HarmonyOS version rather than Android');
  await act(async () => { element('[data-device-id="harmony:MJE0223A28001647"] .tp-known-row').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  assert.match(element('.tp-step-hint').textContent, /重试授权/);
  assert.ok(button('重试授权'), 'denied HarmonyOS USB authorization exposes direct retry button');
  await act(async () => { button('重试授权').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live', 'successful retryHarmonyAuth enters HarmonyOS workbench');
  assert.match(element('.tp-head-sub').textContent, /USB.*HarmonyOS 7\.0\.0/);
  clientState.codex = 'none';
  await act(async () => { button('接入客户端').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { linkSwitch('ChatGPT 与 Codex').click(); });
  await act(async () => { button('应用').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.deepEqual(linkCalls.at(-1), { client: 'codex', platform: 'harmony', device: 'harmony:MJE0223A28001647', linked: true });
  await act(async () => { document.querySelector('.tp-sheet-close').click(); });
  // 切换连接新的鸿蒙设备，核对新旧版本帮助文案与无线调试连接重试。
  items = await openSwitcher();
  await act(async () => { items.find(item => item.textContent.includes('连接新的鸿蒙设备')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'guide');
  assert.match(element('.tp-pair-help').textContent, /HarmonyOS 5 \/ 6 \/ 7.*HarmonyOS 2 \/ 3 \/ 4/);
  await act(async () => { button('无线调试').click(); });
  await act(async () => { setInput('input[aria-label="鸿蒙连接地址"]', '198.51.100.42:5555'); });
  await act(async () => { button('连接设备').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('[role="alert"]').textContent, /连接鸿蒙无线调试失败/);
  failHarmonyConnect = false;
  await act(async () => { button('连接设备').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.match(element('.tp-head-sub').textContent, /无线.*HarmonyOS 7\.0\.0/);
  // 选择旧版 HarmonyOS 4（ADB），工作台仍显示 HarmonyOS 版本号并复用 Android 通道。
  items = await openSwitcher();
  await act(async () => { items.find(item => item.textContent.includes('HUAWEI Mate 40 Pro')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(element('.tp-root').dataset.view, 'live');
  assert.match(element('.tp-head-sub').textContent, /USB.*HarmonyOS 4\.2\.0/);
  await act(async () => { element('.tp-back').click(); });
  await act(async () => { element('.tp-back').click(); });
  assert.ok(container.querySelector('.tp-card'));
  pass('HarmonyOS 5/6/7 HDC auth retry, wireless connect, client linking, and legacy HarmonyOS 2-4 ADB display work end to end');
  pass('device service starts only after an explicit click and maps setup steps to the guide');

  // HeroSMS 接码与租号完整交互闭环（一页直选：单行顶栏、国际号码格式化、后台自动轮询收码）。
  assert.equal(heroSmsCalls.length, 0, 'HeroSMS does not fetch config or remote state before opening');
  await act(async () => { button('HeroSMS').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(element('#tool-panel-sms'));
  await act(async () => { setInput('#smsSetupKey', 'real-test-key'); });
  await act(async () => { button('保存并连接').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.sms-balance').textContent, /余额\s*\$25\.50/);
  assert.equal(container.querySelector('.sms-balance-shared'), null, 'BYOK HeroSMS never renders shared sponsor balance UI');
  assert.equal(container.querySelectorAll('#tool-panel-sms .tp-back').length, 1, 'HeroSMS always renders a single header back button');
  assert.deepEqual(
    [...container.querySelectorAll('#tool-panel-sms [role="tab"]')].map(node => node.textContent.trim()),
    ['接码', '租号', '记录'],
    'HeroSMS tabs never render counts or badges',
  );

  // 接码：第一步先选平台（多列轻卡片网格 + 别名搜索，不提前自动请求 OpenAI 报价）；点选平台进入第二步选国家，支持返回重选平台与栏内下拉快切。
  assert.equal(heroSmsPriceDeferreds.length, 0, 'step 1 platform picker does not pre-fetch OpenAI prices before user chooses a platform');
  assert.equal(container.querySelector('button[aria-label="切换业务"]'), null, 'step 1 hides country-stage service dropdown');
  assert.equal(container.querySelector('.sms-action-row'), null, 'step 1 shows platform grid instead of country rows');
  assert.deepEqual(
    [...container.querySelectorAll('.sms-platform-card')].map(node => node.textContent.trim()),
    ['OpenAI', 'Telegram', 'Claude', 'Apple'],
    'step 1 platform grid lists curated common platforms in priority order and filters obscure entries',
  );
  assert.equal(container.querySelectorAll('.sms-platform-card .sms-app-monogram').length, 0, 'every curated platform card renders a brand icon');
  const setSearchInput = async (selector, val) => {
    const input = document.querySelector(selector);
    const setter = Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value').set;
    await act(async () => {
      setter.call(input, val);
      input.dispatchEvent(new dom.window.Event('input', { bubbles: true }));
      await new Promise(resolve => setTimeout(resolve, 10));
    });
  };
  await setSearchInput('input[aria-label="搜索平台"]', 'openai');
  assert.deepEqual(
    [...container.querySelectorAll('.sms-platform-card')].map(node => node.textContent.trim()),
    ['OpenAI'],
    'searching openai in step 1 returns strictly one OpenAI card',
  );
  await setSearchInput('input[aria-label="搜索平台"]', 'chatgpt');
  assert.deepEqual(
    [...container.querySelectorAll('.sms-platform-card')].map(node => node.textContent.trim()),
    ['OpenAI'],
    'searching chatgpt alias in step 1 resolves cleanly to OpenAI',
  );
  await setSearchInput('input[aria-label="搜索平台"]', '电报');
  assert.deepEqual(
    [...container.querySelectorAll('.sms-platform-card')].map(node => node.textContent.trim()),
    ['Telegram'],
    'searching Chinese alias in step 1 resolves cleanly to Telegram',
  );
  await act(async () => {
    [...container.querySelectorAll('.sms-platform-card')].find(node => node.textContent.trim() === 'Telegram').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(heroSmsPriceDeferreds.length, 1);
  assert.equal(heroSmsPriceDeferreds[0].service, 'tg', 'clicking Telegram enters step 2 and fetches Telegram prices');
  assert.equal(element('#tool-panel-sms .tp-back').getAttribute('aria-label'), '返回选择平台', 'step 2 top back button returns to platform picker');
  assert.equal(element('button[aria-label="切换业务"]').getAttribute('aria-busy'), 'true', 'step 2 service quick-switcher exposes busy state while prices load');
  assert.ok(container.querySelector('.sms-skeleton-list'), 'country list renders skeleton rows while prices load');
  assert.ok(element('button[aria-label="国家排序"]'), 'country list exposes sorting control');

  // 从第二步点左上角返回回到第一步平台网格，再选择 OpenAI 进入第二步，同时验证乱序报价不会覆盖最新业务。
  await act(async () => { element('#tool-panel-sms .tp-back').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(container.querySelector('.sms-platform-grid'), 'clicking back from step 2 returns to step 1 platform picker');
  assert.equal(container.querySelector('input[aria-label="搜索平台"]').value, '', 'returning to step 1 resets prior platform search query');
  await act(async () => {
    [...container.querySelectorAll('.sms-platform-card')].find(node => node.textContent.trim() === 'OpenAI').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(heroSmsPriceDeferreds.length, 2);
  assert.equal(heroSmsPriceDeferreds[1].service, 'dr');
  await act(async () => {
    heroSmsPriceDeferreds[1].resolve({
      service: 'dr',
      tiersDegraded: true,
      retryAfterSecs: 31,
      items: [
        { countryId: 187, countryName: '美国（物理)', countryEng: 'USA', price: 0.2475, retailPrice: null, count: 1500, priceTiers: [] },
        { countryId: 36, countryName: '加拿大', countryEng: 'Canada', price: 0.72, retailPrice: null, count: 3200 },
        { countryId: 78, countryName: '法國', countryEng: 'France', price: 0.85, retailPrice: null, count: 60 },
        { countryId: 172, countryName: '丹麥', countryEng: 'Denmark', price: 0.90, retailPrice: null, count: 40 },
        { countryId: 204, countryName: '纽埃', countryEng: 'Niue', price: 0.15, retailPrice: null, count: 10 },
      ],
    });
  });
  await act(async () => {
    heroSmsPriceDeferreds[0].resolve({ service: 'tg', items: [{ countryId: 16, countryName: '英国', countryEng: 'UK', price: 0.20, retailPrice: null, count: 50 }] });
  });
  assert.ok(container.textContent.includes('美国') && !container.textContent.includes('英国'), 'out-of-order HeroSMS price response does not overwrite latest selected service');
  assert.equal(element('button[aria-label="切换业务"]').getAttribute('aria-busy'), null, 'service trigger clears busy state once latest prices arrive');
  assert.equal(container.querySelector('.sms-skeleton-list'), null, 'skeleton rows clear once latest prices arrive');

  // 第二步栏内下拉快捷切平台：切到 Claude 立即展示加载骨架，再直接切回 OpenAI 不锁死。
  await act(async () => { element('button[aria-label="切换业务"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.deepEqual(
    [...document.querySelectorAll('.sms-service-option')].map(node => node.textContent.trim()),
    ['OpenAI', 'Telegram', 'Claude', 'Apple'],
    'step 2 quick dropdown lists curated platforms in priority order',
  );
  await act(async () => {
    [...document.querySelectorAll('.sms-service-option')].find(node => node.textContent.trim() === 'Claude').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(heroSmsPriceDeferreds.length, 3);
  assert.equal(heroSmsPriceDeferreds[2].service, 'acz');
  assert.equal(element('button[aria-label="切换业务"]').getAttribute('aria-busy'), 'true', 'service trigger shows loading state immediately on platform switch');
  assert.ok(container.querySelector('.sms-skeleton-list'), 'switching platforms shows skeleton rows instead of stale previous-platform countries');
  assert.equal(container.querySelectorAll('.sms-action-row').length, 0, 'stale previous-platform rows are never clickable while switching');
  await act(async () => { element('button[aria-label="切换业务"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    [...document.querySelectorAll('.sms-service-option')].find(node => node.textContent.trim() === 'OpenAI').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(heroSmsPriceDeferreds.length, 4);
  assert.equal(heroSmsPriceDeferreds[3].service, 'dr');
  assert.equal(container.querySelector('.sms-scroll')?.getAttribute('data-refreshing'), 'true', 'returning to already-loaded platform dims existing list gently while refreshing');
  await act(async () => {
    heroSmsPriceDeferreds[3].resolve({
      service: 'dr',
      tiersDegraded: true,
      retryAfterSecs: 25,
      items: [
        { countryId: 187, countryName: '美国（物理)', countryEng: 'USA', price: 0.2475, retailPrice: null, count: 1500, priceTiers: [] },
        { countryId: 36, countryName: '加拿大', countryEng: 'Canada', price: 0.72, retailPrice: null, count: 3200 },
        { countryId: 78, countryName: '法國', countryEng: 'France', price: 0.85, retailPrice: null, count: 60 },
        { countryId: 172, countryName: '丹麥', countryEng: 'Denmark', price: 0.90, retailPrice: null, count: 40 },
        { countryId: 204, countryName: '纽埃', countryEng: 'Niue', price: 0.15, retailPrice: null, count: 10 },
      ],
    });
  });
  assert.equal(container.textContent.includes('纽埃'), false, 'non-curated obscure countries are filtered out');
  assert.equal(container.textContent.includes('法国') && container.textContent.includes('丹麦'), true, 'Traditional Chinese and noisy HeroSMS country names normalize to Simplified Chinese');
  assert.equal(container.querySelectorAll('.sms-action-row .sms-flag-fallback').length, 0, 'every curated country renders a real colored flag SVG');
  await setSearchInput('input[aria-label="搜索国家"]', '法国');
  assert.deepEqual([...container.querySelectorAll('.sms-action-row .sms-row-title')].map(n => n.textContent), ['法国'], 'simplified Chinese country search matches normalized France');
  await setSearchInput('input[aria-label="搜索国家"]', 'fr');
  assert.deepEqual([...container.querySelectorAll('.sms-action-row .sms-row-title')].map(n => n.textContent), ['法国'], 'ISO country code search matches France');
  await setSearchInput('input[aria-label="搜索国家"]', '');
  assert.equal(container.textContent.includes('库存'), false, 'country list omits stock count noise');
  assert.equal(container.querySelectorAll('.sms-action-row')[0].querySelector('.sms-row-title').textContent, '美国', 'default sort orders recommended/lowest price first');
  await act(async () => { element('button[aria-label="国家排序"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  const sortLabels = [...document.querySelectorAll('[role="option"]')].map(node => node.textContent.trim());
  for (const expectedSort of ['默认推荐', '到达率优先', '热门优先', '价格从低到高', '价格从高到低', '零售价从低到高', '可用数量从多到少', '按国家名称']) {
    assert.ok(sortLabels.includes(expectedSort), `country sort menu exposes ${expectedSort}`);
  }
  await act(async () => {
    const opt = [...document.querySelectorAll('[role="option"]')].find(node => node.textContent.trim() === '可用数量从多到少');
    const down = new dom.window.MouseEvent('pointerdown', { bubbles: true, button: 0, buttons: 1 });
    Object.defineProperty(down, 'pointerType', { value: 'mouse' });
    opt.dispatchEvent(down);
    opt.click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(container.querySelectorAll('.sms-action-row')[0].querySelector('.sms-row-title').textContent, '加拿大', 'quantity sort reorders countries by available stock');
  assert.ok(container.querySelector('.sms-action-row .sms-flag'), 'country rows render flag icons');
  assert.ok(container.querySelector('.sms-service-trigger .sms-app-icon'), 'service trigger renders software icon');
  await act(async () => { [...container.querySelectorAll('.sms-action-row')].find(r => r.textContent.includes('美国')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.equal(heroSmsCalls.some(call => call.action === 'requestNumber'), false, 'clicking a country opens purchase dialog before deducting balance');
  assert.ok(document.querySelector('.sms-purchase-dialog'), 'compact purchase dialog opens');
  // 限流降级无档位时，弹窗明确提示并支持就地点击「刷新档位」补齐档位选择器，无需关闭重开。
  assert.match(document.querySelector('.sms-tier-degraded')?.textContent || '', /平台限流.*刷新档位/, 'degraded rate-limit fallback surfaces clear inline refresh action');
  await act(async () => {
    [...document.querySelectorAll('.sms-purchase-dialog button')].find(b => b.textContent.trim() === '刷新档位').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(heroSmsPriceDeferreds.length, 5);
  assert.equal(heroSmsPriceDeferreds[4].service, 'dr');
  await act(async () => {
    heroSmsPriceDeferreds[4].resolve({
      service: 'dr',
      tiersDegraded: false,
      items: [
        {
          countryId: 187,
          countryName: '美国（物理)',
          countryEng: 'USA',
          price: 0.2475,
          retailPrice: 0.715,
          count: 1500,
          priceTiers: [
            { price: 0.2475, priceRaw: '0.2475', count: 1000, cumulativeCount: 1000 },
            { price: 0.55, priceRaw: '0.5500', count: 350, cumulativeCount: 1350 },
            { price: 0.757, priceRaw: '0.7570', count: 150, cumulativeCount: 1500 },
          ],
        },
        { countryId: 36, countryName: '加拿大', countryEng: 'Canada', price: 0.72, retailPrice: null, count: 3200 },
        { countryId: 78, countryName: '法國', countryEng: 'France', price: 0.85, retailPrice: null, count: 60 },
        { countryId: 172, countryName: '丹麥', countryEng: 'Denmark', price: 0.90, retailPrice: null, count: 40 },
        { countryId: 204, countryName: '纽埃', countryEng: 'Niue', price: 0.15, retailPrice: null, count: 10 },
      ],
    });
  });
  assert.equal(document.querySelector('.sms-tier-degraded'), null, 'in-place refresh clears degraded notice once tiers arrive');
  for (const modeLabel of ['短信', 'FlashCall + 短信', '语音']) {
    assert.ok([...document.querySelectorAll('[role="radio"]')].some(r => r.textContent.trim() === modeLabel), `purchase dialog exposes ${modeLabel}`);
  }
  assert.equal(document.body.textContent.includes('如果未收到验证码'), false, 'refund boilerplate notice is omitted for a clean card');
  await act(async () => {
    [...document.querySelectorAll('[role="radio"]')].find(r => r.textContent.trim() === '语音').click();
    await new Promise(resolve => setTimeout(resolve, 10));
  });
  assert.ok(document.querySelector('.sms-purchase-dialog button[aria-label="价格档位"]'), 'purchase dialog exposes price tier selector when multiple tiers exist');
  assert.equal(document.querySelector('.sms-purchase-dialog button[aria-label="运营商"]'), null, 'purchase dialog omits conflicting operator selector');
  await act(async () => { document.querySelector('.sms-purchase-dialog button[aria-label="价格档位"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(document.querySelector('.sms-tier-spec-card')?.textContent?.includes('当前余量'), 'opening price tier menu renders companion spec card with stock count');
  await act(async () => {
    const tierOpt = [...document.querySelectorAll('.sms-tier-picker-option')].find(node => node.textContent.trim() === '$0.757');
    assert.ok(tierOpt, 'tier menu lists clean $0.757 option without inline stock noise');
    tierOpt.dispatchEvent(new dom.window.PointerEvent('pointermove', { bubbles: true }));
    await new Promise(resolve => setTimeout(resolve, 10));
  });
  const specText = document.querySelector('.sms-tier-spec-card')?.textContent ?? '';
  assert.ok(specText.includes('当前余量') && specText.includes('150'), 'hovering a price tier displays current stock clearly in companion card');
  assert.equal(specText.includes('$0.757'), false, 'companion spec card does not repeat the hovered price title');
  await act(async () => {
    const tierOpt = [...document.querySelectorAll('.sms-tier-picker-option')].find(node => node.textContent.includes('$0.757'));
    tierOpt.click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.ok(document.querySelector('.sms-purchase-price')?.textContent?.includes('$0.757'), 'selecting a tier updates dialog price immediately');
  assert.equal(document.querySelector('.sms-purchase-stock'), null, 'purchase dialog omits redundant bottom-left stock label');
  await act(async () => {
    [...document.querySelectorAll('button')].find(b => b.textContent.trim() === '购买').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  const reqPayload = heroSmsCalls.find(call => call.action === 'requestNumber')?.data;
  assert.equal(reqPayload?.verification, 2, 'selected verification mode is sent to requestNumber');
  assert.equal(reqPayload?.maxPrice, 0.757, 'selected tier price is sent as maxPrice');
  assert.equal(reqPayload?.maxPriceRaw, '0.7570', 'raw tier price string is preserved');
  assert.equal(reqPayload?.fixedPrice, true, 'fixedPrice=true is sent when a concrete tier is chosen');
  assert.equal(reqPayload?.operator, undefined, 'requestNumber does not send conflicting operator filter');
  assert.ok(container.textContent.includes('+1 (202) 555-0199'), 'phone number formats with country code and area-code parentheses');
  assert.equal(element('.sms-focus-phone').tagName, 'SPAN', 'phone number uses selectable span rather than drag-blocking button');
  assert.ok(element('.sms-subhead').firstElementChild.classList.contains('sms-subhead-left'), 'context/order bar sits on the left of subhead');
  assert.ok(element('.sms-subhead').lastElementChild.classList.contains('sms-tabs'), 'mode tabs sit on the right of subhead');
  assert.equal(container.querySelector('.sms-dot'), null, 'waiting state never renders a colored blinking dot');
  assert.equal(container.querySelectorAll('.sms-focus-steps > li').length, 2, 'focus view uses a compact 2-step vertical rail');
  assert.equal(container.querySelector('.sms-focus-steps > li h2')?.textContent?.trim(), '将下方号码填入 OpenAI', 'step 1 heading dynamically names the active platform');
  assert.equal(container.querySelector('.sms-wait-hint'), null, 'no extra waiting hint is shown during the initial 2 minutes');
  const cooldownRetryBtn = container.querySelector('.sms-retry-icon-btn');
  assert.ok(cooldownRetryBtn, 'waiting state displays icon-only 重新取号 button beside countdown mask');
  assert.equal(cooldownRetryBtn.disabled, true, '重新取号 stays disabled during the 2-minute cancel cooldown');
  assert.equal(cooldownRetryBtn.getAttribute('data-cooling'), 'true', '重新取号 shows cooling progress ring while waiting under 2 minutes');
  assert.ok(cooldownRetryBtn.querySelector('.sms-retry-ring'), 'cooldown state renders clean circular progress ring');
  assert.equal(container.querySelector('.sms-help-faq')?.open, false, 'bottom FAQ disclosure starts collapsed');
  assert.ok(
    [...container.querySelectorAll('.sms-faq button')].some(b => b.textContent.trim() === '复制不含区号'),
    'bottom FAQ exposes direct local-number copy action',
  );
  assert.ok(
    [...container.querySelectorAll('.sms-faq button')].some(b => b.textContent.trim() === '取消并退款'),
    'bottom FAQ exposes direct clickable cancel-and-refund action while waiting',
  );
  assert.ok(container.querySelector('.sms-code-mask .sms-code-mask-timer'), 'countdown timer renders directly on top of the frosted mask');
  assert.ok(container.querySelector('.sms-context-bar .sms-flag') && container.querySelector('.sms-context-bar .sms-app-icon'), 'concentrated top bar displays service icon and country flag');
  assert.ok(button('取消并退款'), 'waiting state exposes clear cancel and refund action in top bar');
  assert.equal(container.querySelectorAll('.sms-action-row').length, 0, 'active verification view never stacks country catalog underneath');
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 2300)); });
  assert.ok(container.textContent.includes('654321'), 'background polling automatically receives first verification code');
  assert.equal(element('.sms-focus-code').tagName, 'SPAN', 'verification code uses selectable span rather than drag-blocking button');
  assert.equal(container.textContent.includes('Your code is 654321'), false, 'raw SMS text stays hidden while details disclosure is collapsed');
  const detailsEl = container.querySelector('.sms-focus-disclosures > .sms-code-details');
  assert.ok(detailsEl, 'received code places 查看验证码信息 disclosure as sibling of FAQ');
  assert.equal(detailsEl.open, false, 'verification details disclosure starts collapsed');
  await act(async () => { detailsEl.querySelector('summary').click(); await new Promise(resolve => setTimeout(resolve, 15)); });
  assert.equal(detailsEl.open, true, 'clicking 查看验证码信息 expands details panel');
  const detailsBodyText = detailsEl.querySelector('.sms-faq-body')?.textContent ?? '';
  assert.ok(
    detailsBodyText.includes('Your code is 654321')
    && detailsBodyText.includes('运营商')
    && detailsBodyText.includes('$0.757')
    && detailsBodyText.includes('act-501')
    && detailsBodyText.includes('取号时间')
    && detailsBodyText.includes('收码时间'),
    'expanded verification details panel shows raw SMS text, operator, cost, timestamps, and order ID',
  );
  assert.equal(button('完成'), undefined, 'no mandatory 完成 button');
  assert.equal(button('重新选号'), undefined, 'no separate 重新选号 button clutters the stage');
  assert.equal(button('收下一条短信'), undefined, 'multi-SMS reception happens automatically without a manual retry button');
  assert.ok(
    heroSmsCalls.some(call => call.action === 'setActivationStatus' && call.data?.status === 3),
    'receiving first code silently arms status=3 in background for subsequent SMS',
  );
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 2300)); });
  assert.deepEqual(
    [...container.querySelectorAll('.sms-code-stack .sms-focus-code')].map(n => n.textContent.trim()),
    ['654321', '987654'],
    'subsequent SMS codes automatically stack vertically underneath the first code',
  );
  assert.ok(
    (detailsEl.querySelector('.sms-faq-body')?.textContent ?? '').includes('Your code is 987654'),
    'subsequent SMS raw text appends cleanly inside verification details panel',
  );
  assert.ok(button('释放号码'), 'received code exposes clear status=6 release-number action');
  await act(async () => { button('选号').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(
    heroSmsCalls.some(call => call.action === 'setActivationStatus' && call.data?.status === 6),
    'leaving received code via concentrated bar back action silently completes the order in background',
  );
  assert.equal(container.querySelector('.sms-focus'), null, 'concentrated bar 选号 button returns straight from received code to country list');

  // 官方到达率排序、高到低号池档位、运营商默认推荐（最高到达率）与满 2 分钟换号重取 / 换国家。
  await act(async () => { element('button[aria-label="国家排序"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    const recOpt = [...document.querySelectorAll('[role="option"]')].find(node => node.textContent.trim() === '默认推荐');
    const downRec = new dom.window.MouseEvent('pointerdown', { bubbles: true, button: 0, buttons: 1 });
    Object.defineProperty(downRec, 'pointerType', { value: 'mouse' });
    recOpt.dispatchEvent(downRec);
    recOpt.click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  await act(async () => { element('button[aria-label="切换业务"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    [...document.querySelectorAll('.sms-service-option')].find(node => node.textContent.trim() === 'Apple').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  const wxDeferred = heroSmsPriceDeferreds.at(-1);
  assert.equal(wxDeferred.service, 'wx');
  await act(async () => {
    wxDeferred.resolve({
      service: 'wx',
      tiersDegraded: false,
      items: [
        {
          countryId: 52,
          countryName: '泰国',
          countryEng: 'Thailand',
          price: 0.65,
          retailPrice: 0.90,
          count: 220,
          rank: 0,
          rate: 61,
          popularRank: 2,
          operators: [{ code: 'truemove', rate: 73, share: 62 }, { code: 'dtac', rate: 48, share: 25 }],
          priceTiers: [
            { price: 0.55, priceRaw: '0.5500', count: 80 },
            { price: 0.65, priceRaw: '0.6500', count: 90 },
            { price: 1.10, priceRaw: '1.1000', count: 50 },
          ],
        },
        {
          countryId: 16,
          countryName: '英国',
          countryEng: 'United Kingdom',
          price: 0.30,
          retailPrice: 0.50,
          count: 900,
          rank: 1,
          rate: 8,
          popularRank: 0,
          priceTiers: [{ price: 0.30, priceRaw: '0.3000', count: 900 }],
        },
        {
          countryId: 187,
          countryName: '美国',
          countryEng: 'USA',
          price: 0.50,
          retailPrice: 0.75,
          count: 500,
          rank: 2,
          rate: 31,
          popularRank: 1,
          priceTiers: [{ price: 0.50, priceRaw: '0.5000', count: 500 }],
        },
      ],
    });
  });
  const wxRows = [...container.querySelectorAll('.sms-action-row')];
  assert.deepEqual(wxRows.map(r => r.querySelector('.sms-row-title').textContent), ['泰国', '英国', '美国'], 'default order follows backend deliverability rank');
  assert.equal(wxRows[0].querySelector('.sms-offer-rate'), null, 'country rows omit unexplained bare percentages');
  assert.equal(wxRows[1].getAttribute('data-low-rate'), 'true', 'deliverability < 15% is subtly dimmed');
  await act(async () => {
    wxRows[0].dispatchEvent(new dom.window.PointerEvent('pointermove', { bubbles: true }));
    await new Promise(resolve => setTimeout(resolve, 15));
  });
  const countryCardText = document.querySelector('.sms-country-spec-card')?.textContent ?? '';
  assert.ok(countryCardText.includes('近 24 小时到达率') && countryCardText.includes('61%') && countryCardText.includes('当前余量') && countryCardText.includes('220'), 'hovering a country row reveals labeled deliverability and stock in unified companion card');
  // Single-operator v1 country keeps stable 运营商 row as static 任意运营商 without flashing/vanishing.
  await act(async () => { wxRows[1].click(); await new Promise(resolve => setTimeout(resolve, 40)); });
  assert.equal(document.querySelector('.sms-purchase-dialog button[aria-label="运营商"]'), null, 'single-operator country does not show redundant operator dropdown');
  assert.ok([...document.querySelectorAll('.sms-purchase-dialog .sms-purchase-static')].some(el => el.textContent.trim() === '任意运营商'), 'single-operator country keeps stable static 任意运营商 row');
  await act(async () => {
    [...document.querySelectorAll('.sms-purchase-dialog button')].find(b => b.textContent.trim() === '取消').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  await act(async () => { wxRows[0].click(); await new Promise(resolve => setTimeout(resolve, 40)); });
  const opTrigger = document.querySelector('.sms-purchase-dialog button[aria-label="运营商"]');
  assert.ok(opTrigger, 'purchase dialog exposes live operator picker when operator offers exist');
  assert.equal(opTrigger.textContent.trim(), 'TrueMove H', 'operator trigger shows clean name without unexplained bare percentage');
  await act(async () => { opTrigger.click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  const opCardText = document.querySelector('.sms-operator-spec-card')?.textContent ?? '';
  assert.ok(opCardText.includes('近 24 小时到达率') && opCardText.includes('73%') && opCardText.includes('当前余量') && opCardText.includes('140') && opCardText.includes('默认价格'), 'opening operator picker renders unified companion card explaining deliverability, stock, and price');
  await act(async () => { opTrigger.click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  await act(async () => { document.querySelector('.sms-purchase-dialog button[aria-label="价格档位"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  const tierLabels = [...document.querySelectorAll('.sms-tier-picker-option')].map(n => n.textContent.trim());
  assert.deepEqual(tierLabels, ['默认分配', '$0.85', '$0.65', '$1.10'], 'operator price tiers prioritize <=$1 pools high-to-low with >$1 pools below');
  await act(async () => { document.querySelector('.sms-purchase-dialog button[aria-label="价格档位"]').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  await act(async () => {
    [...document.querySelectorAll('.sms-purchase-dialog button')].find(b => b.textContent.trim() === '购买').click();
    await new Promise(resolve => setTimeout(resolve, 30));
  });
  const thReq = heroSmsCalls.filter(c => c.action === 'requestNumber').at(-1)?.data;
  assert.equal(thReq?.country, 52);
  assert.equal(thReq?.operator, 'truemove', 'purchase sends auto-selected highest-deliverability operator');
  assert.ok(container.querySelector('.sms-context-bar')?.textContent?.includes('TrueMove H'), 'waiting context bar shows assigned operator');
  const activeRetryIcon = container.querySelector('.sms-retry-icon-btn');
  assert.ok(activeRetryIcon, 'waiting past 2 minutes exposes active icon-only 重新取号 button');
  assert.equal(activeRetryIcon.disabled, false, '重新取号 icon becomes clickable once 2-minute cooldown elapses');
  assert.equal(activeRetryIcon.getAttribute('aria-label'), '重新取号');
  await act(async () => { activeRetryIcon.click(); await new Promise(resolve => setTimeout(resolve, 30)); });
  assert.ok(heroSmsCalls.some(c => c.action === 'setActivationStatus' && c.data?.id === 'act-th-1' && c.data?.status === 8), '重新取号 cancels the stale order');
  const thRetryReq = heroSmsCalls.filter(c => c.action === 'requestNumber').at(-1)?.data;
  assert.equal(thRetryReq?.country, 52);
  assert.equal(thRetryReq?.operator, 'truemove', '重新取号 reuses the chosen operator');
  await act(async () => { button('取消并退款').click(); await new Promise(resolve => setTimeout(resolve, 30)); });
  assert.equal(container.querySelector('.sms-focus'), null, '取消并退款 returns directly to country selection');
  await act(async () => { element('button[aria-label="切换业务"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    [...document.querySelectorAll('.sms-service-option')].find(node => node.textContent.trim() === 'OpenAI').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  await act(async () => {
    heroSmsPriceDeferreds.at(-1).resolve({
      service: 'dr',
      tiersDegraded: false,
      items: [{ countryId: 187, countryName: '美国', countryEng: 'USA', price: 0.2475, retailPrice: 0.715, count: 1500 }],
    });
  });

  // 租号：从接码列表点击国家 -> 在「购买或自定义」弹窗选择 24 小时租期 -> 购买后自动跳转至「租号」页 -> 短信收件箱 -> 行内续租 -> 更多菜单结束租号。
  await act(async () => { [...container.querySelectorAll('.sms-action-row')].find(r => r.textContent.includes('美国')).click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => { document.querySelector('.sms-purchase-dialog button[aria-label="时长"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    const opt24 = [...document.querySelectorAll('[role="option"]')].find(node => node.textContent.trim() === '24 小时');
    const down24 = new dom.window.MouseEvent('pointerdown', { bubbles: true, button: 0, buttons: 1 });
    Object.defineProperty(down24, 'pointerType', { value: 'mouse' });
    opt24.dispatchEvent(down24);
    opt24.click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  await act(async () => {
    [...document.querySelectorAll('button')].find(b => b.textContent.trim() === '购买').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.ok(container.textContent.includes('+1 (202) 555-0888'));
  assert.equal(button('租用号码'), undefined, 'active rents view omits redundant 租用号码 button');
  assert.equal(container.querySelectorAll('.sms-action-row').length, 0, 'active rents view only displays rented numbers');
  await act(async () => { button('短信').click(); await new Promise(resolve => setTimeout(resolve, 10)); });
  await act(async () => { button('短信').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(container.textContent.includes('918273'));
  await act(async () => { button('续租').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.match(element('.sms-extend-quote').textContent, /\$3\.25/);
  await act(async () => { button('确认续租').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(heroSmsRents[0]?.endDate === '2026-12-04 12:00:00');
  await act(async () => { element('button[aria-label="12025550888 的更多操作"]').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  await act(async () => {
    [...document.querySelectorAll('[role="menuitem"]')].find(i => i.textContent.trim() === '结束租号').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  await act(async () => {
    [...document.querySelectorAll('button')].find(b => b.textContent.trim() === '结束租号').click();
    await new Promise(resolve => setTimeout(resolve, 20));
  });
  assert.equal(heroSmsRents.length, 0);

  // 记录：单行展示格式化国际号码与验证码，点返回回到工具首页。
  await act(async () => { [...container.querySelectorAll('#tool-panel-sms [role="tab"]')].find(t => t.textContent.trim() === '记录').click(); await new Promise(resolve => setTimeout(resolve, 20)); });
  assert.ok(container.textContent.includes('+1 (202) 555-0199') && container.textContent.includes('+1 (202) 555-0888'));
  await act(async () => { element('#tool-panel-sms .tp-back').click(); });
  assert.ok(container.querySelector('.tp-home .tp-card'));
  pass('HeroSMS activation, country sorting, out-of-order price loading, rent inbox, extension, completion and history work end to end');
  await act(async () => { button('文档转 Markdown').click(); });
  assert.equal(element('#tool-panel-excel').closest('[hidden]'), null);
  assert.deepEqual(
    [...container.querySelectorAll('#tool-panel-excel .docmd-tabs [role="tab"]')].map(node => node.textContent.trim()),
    ['飞书文档', 'Excel 表格'],
    'Docs to Markdown places Feishu Docs first before Excel',
  );
  assert.equal(element('#feishuPanel').hidden, false, 'Feishu Docs tab is visible by default');
  assert.ok(element('#feishuLinksInput'), 'Feishu Docs exposes borderless link input immediately');
  assert.equal(container.querySelector('#feishuOutputDirBtn'), null, 'output directory lives inside settings instead of cluttering the primary canvas');
  const feishuSettingsLabels = [...container.querySelectorAll('#excelSettings .fr-label')].map(n => n.textContent.trim());
  assert.ok(feishuSettingsLabels.includes('模型服务') && feishuSettingsLabels.includes('识别模型') && feishuSettingsLabels.includes('导出目录') && feishuSettingsLabels.includes('同时导出子页面') && feishuSettingsLabels.includes('导出正文外链') && feishuSettingsLabels.includes('飞书账号'), 'Feishu tab shows shared and Feishu-specific settings');
  await act(async () => { drop(['/a.xlsx', '/b.csv']); drop(['/duplicate.xlsx']); });
  const excelSettingsLabels = [...container.querySelectorAll('#excelSettings .fr-label')].map(n => n.textContent.trim());
  assert.deepEqual(excelSettingsLabels, ['导出目录', '模型服务', '识别模型'], 'Excel tab shows only shared settings with Export Dir fixed at top');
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
