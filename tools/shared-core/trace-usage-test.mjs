import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { createRequire } from 'node:module';
import vm from 'node:vm';
import esbuild from 'esbuild';
import { JSDOM, VirtualConsole } from 'jsdom';
import { rawTextPlugin } from '../build/raw-text-plugin.mjs';

const root = resolve(process.argv[2] || resolve(import.meta.dirname, '../..'));
const cases = JSON.parse(await readFile(resolve(import.meta.dirname, 'trace-usage-cases.json'), 'utf8'));
const browser = {};
vm.runInNewContext(await readFile(resolve(root, 'src/shared/trace-usage.browser.js'), 'utf8'), { window: browser });
const compiled = await esbuild.build({ stdin: { contents: `export { estimateCostUsd, estimateCostBreakdown, findModelPrice } from './src/shared/trace-pricing'; export { renderTapViewerHtml } from './src/renderer/trace/viewerHtml';`, resolveDir: root }, bundle: true, platform: 'node', format: 'cjs', write: false, plugins: [rawTextPlugin] });
const mod = { exports: {} };
new Function('require', 'module', 'exports', compiled.outputFiles[0].text)(createRequire(resolve(root, 'package.json')), mod, mod.exports);
const { estimateCostUsd, estimateCostBreakdown, renderTapViewerHtml } = mod.exports;
const normalizeUsage = (raw, wire, request) => browser.XwXNormalizeTraceUsage(raw, wire, undefined, request);
const errors = [], virtualConsole = new VirtualConsole();
virtualConsole.on('jsdomError', error => errors.push(error.message));
const dom = new JSDOM(renderTapViewerHtml({ state: { active: false, rootPath: '/synthetic', sessions: [], traces: [] }, mode: 'static' }), {
  url: 'http://localhost/', runScripts: 'dangerously', pretendToBeVisual: true, virtualConsole,
  beforeParse(w) { w.matchMedia = () => ({ matches: true, addEventListener() {}, removeEventListener() {} }); w.ResizeObserver = class { observe() {} disconnect() {} }; w.CSS = { escape: value => value }; }
});
const plain = value => JSON.parse(JSON.stringify(value));
function aggregate(u) {
  return { version: 2, input: u.inputUncachedTokens || 0, inputTotal: u.inputTotalTokens,
    inputTotalComplete: u.inputTotalTokens !== undefined && (u.inputIncludesCache === true || !(u.incompleteFields || []).some(f => ['cacheRead','cacheWrite'].includes(f))),
    output: u.outputTokens || 0, cacheRead: u.cacheReadTokens || 0, cacheCreation: u.cacheCreationTokens || 0,
    cacheCreation5m: u.cacheCreation5mTokens, cacheCreation1h: u.cacheCreation1hTokens,
    total: u.totalTokens || 0, incompleteFields: u.incompleteFields, invalidFields: u.invalidFields };
}
try {
  await new Promise(resolve => setTimeout(resolve, 50));
  assert.deepEqual(errors, []);
  const geminiRaw = { promptTokenCount: 491177, cachedContentTokenCount: 488944, candidatesTokenCount: 112, thoughtsTokenCount: 22, totalTokenCount: 491311 };
  for (const normalize of [browser.XwXNormalizeTraceUsage, dom.window.XwXNormalizeTraceUsage]) {
    const actual = normalize(geminiRaw, 'gemini');
    assert.equal(actual.inputTotalTokens, 491177);
    assert.equal(actual.inputUncachedTokens, 2233);
    assert.equal(actual.cacheReadTokens, 488944);
    assert.equal(actual.cacheCreationTokens, 0);
    assert.equal(actual.outputTokens, 134, 'thinking is included in output once');
    assert.equal(actual.reasoningTokens, 22);
    assert.deepEqual(plain(actual.incompleteFields), []);
    const invalid = normalize({ ...geminiRaw, cachedContentTokenCount: null }, 'gemini');
    assert.ok(invalid.invalidFields.includes('cacheRead'));
    assert.equal(invalid.inputUncachedTokens, undefined);
  }
  const geminiView = dom.window.usageOf({ usage: { inputTotalTokens: 999, outputTokens: 999 }, usageEvidence: { upstream: { protocol: 'gemini', raw: geminiRaw } } });
  assert.equal(geminiView.inputUncachedTokens, 2233);
  assert.equal(geminiView.outputTokens, 134);
  assert.equal(geminiView.totalTokens, 491311);
  assert.equal(dom.window.XwXNormalizeTraceUsage({ promptTokenCount: 10, candidatesTokenCount: 2, totalTokenCount: 12 }, 'gemini').cacheReadTokens, 0);
  for (const find of [mod.exports.findModelPrice, dom.window.findModelPrice]) {
    assert.equal(find('gpt-5-codex'), undefined, 'absent catalog rows do not inherit hand-written family prices');
    assert.equal(find('gpt-5.7'), undefined, 'new model versions do not inherit generic legacy prices');
    assert.equal(find('gpt-5.60'), undefined, 'version boundaries also apply to decimal versions');
  }
  for (const item of cases) {
    for (const [name, normalize] of [['shared browser', browser.XwXNormalizeTraceUsage], ['actual Viewer', dom.window.XwXNormalizeTraceUsage]]) {
      const result = plain(normalize(item.raw, item.wire, undefined, item.request));
      for (const [field, expected] of Object.entries(item.expected)) assert.deepEqual(result[field], expected, `${item.name}: ${name}/${field}`);
    }
    const result = dom.window.usageOf({ request:{body:item.request}, usageEvidence: { upstream: { protocol: item.wire, raw: item.raw } } });
    for (const [field, expected] of Object.entries(item.expected)) assert.deepEqual(plain(result)[field], expected, `${item.name}: historical Viewer/${field}`);
    const repaired = dom.window.usageOf({ request:{body:item.request}, usage: { version: 2, inputTotalTokens: 999, inputUncachedTokens: 999, outputTokens: 999,incompleteFields:['cacheRead','cacheWrite','output'],invalidFields:['cacheWriteTtl'] }, usageEvidence: { upstream: { protocol: item.wire, raw: item.raw } } });
    for (const [field, expected] of Object.entries(item.expected)) assert.deepEqual(plain(repaired)[field], expected, `${item.name}: historical Viewer overrides stale canonical usage/${field}`);
    assert.deepEqual(plain(repaired).incompleteFields,plain(result).incompleteFields,'actual upstream evidence clears obsolete completeness flags');
  }
  const price = { protocol: 'openai', input: 1, output: 2, cacheRead: .1, cacheWritePolicy: 'input' };
  const missingWrite = aggregate(normalizeUsage({ input_tokens: 100, output_tokens: 5, input_tokens_details: { cached_tokens: 60 } }, 'openai-responses'));
  const missingRead = aggregate(normalizeUsage({ input_tokens: 100, output_tokens: 5, input_tokens_details: { cache_write_tokens: 0 } }, 'openai-responses'));
  const ttl = aggregate(normalizeUsage(cases.find(c => c.name === 'compatible-chat-inclusive-ttl').raw, 'openai-chat-completions'));
  for (const estimate of [estimateCostUsd, dom.window.estimateCostUsd]) {
    assert.ok(Math.abs(estimate(missingWrite, price) - .000056) < 1e-12, 'unknown write count still prices at input when the explicit policy charges identically');
    assert.equal(estimate(missingWrite, { ...price, cacheWrite: 1.25 }), undefined, 'premium writes cannot be guessed');
    assert.equal(estimate(missingRead, price), undefined, 'unknown cache hits at discounted rates cannot be guessed');
    assert.ok(Math.abs(estimate(missingRead, { ...price, cacheRead: 1 }) - .00011) < 1e-12, 'uniform input rates make read detail immaterial');
    assert.ok(Math.abs(estimate(ttl, { ...price, protocol: 'anthropic', cacheWrite: 1.25 }) - .0000685) < 1e-12);
    assert.equal(estimate({ ...ttl, cacheCreation5m: undefined, cacheCreation1h: undefined }, { ...price, protocol: 'anthropic', cacheWrite: 1.25 }), undefined);
    assert.equal(estimate({ ...ttl, cacheCreation5m: 4, cacheCreation1h: 3 }, { ...price, protocol: 'anthropic', cacheWrite: 1.25 }), undefined, 'partial historical TTL aggregates cannot silently price the remainder at 5 minutes');
    assert.equal(estimate(ttl, { ...price, cacheStoragePerHour: 1 }), undefined, 'hourly storage is outside token-only evidence');
    assert.equal(estimate({ ...ttl, invalidFields: ['cacheWriteTtl'] }, price), undefined);
  }
  const partialCases = JSON.parse(await readFile(resolve(import.meta.dirname, 'trace-cost-cases.json'), 'utf8'));
  for (const { name, usage: u, price: p, cost, complete } of partialCases) {
    for (const estimate of [estimateCostBreakdown, dom.window.estimateCostBreakdown]) {
      const clean = Object.fromEntries(Object.entries(u).filter(([,v]) => v !== null));
      const cleanPrice = Object.fromEntries(Object.entries(p).filter(([,v]) => v !== null));
      const result = estimate(clean, cleanPrice);
      assert.equal(result.complete, complete, name);
      assert.ok(Math.abs(result.cost - cost) < 1e-12, name + ': ' + result.cost);
    }
  }
  const invalidUsage = { ...ttl, invalidFields: ['cacheWriteTtl'] };
  dom.window.eval('PRICE_RULES.unshift(' + JSON.stringify({ ...price, match: 'exact', modelId: 'partial-fixture', tokens: ['partial-fixture'] }) + ')');
  const info = dom.window.sessionCostInfo({ usageByModel: { 'partial-fixture': invalidUsage, 'unpriced-fixture': ttl } });
  assert.ok(Math.abs(info.cost - .000036) < 1e-12);
  assert.equal(info.unpriced, undefined, 'known amounts no longer add unpriced-request fallback hints');
  const matrix = dom.window.renderTokenMatrix([{ usageByModel: { 'partial-fixture': invalidUsage } }]);
  assert.doesNotMatch(matrix, /部分上游用量异常|Some upstream usage is invalid|未计价请求/);
  assert.doesNotMatch(matrix, /错误\*|Error\*|\d\*/);
  assert.match(matrix, /\$0\.000036<\/td>/);
  assert.doesNotMatch(matrix, /\$0\.0000\*/);
  assert.doesNotMatch(matrix, /excluded from the total|未计入合计/);
  const knownZero = {request:{model:'partial-fixture'},usage:{version:2,inputUncachedTokens:0,inputTotalTokens:100,inputIncludesCache:true,cacheReadTokens:100,cacheCreationTokens:0,outputTokens:0,totalTokens:100}};
  const unknown = {request:{model:'partial-fixture'},usage:{version:2,incompleteFields:['input','output','cacheRead','cacheWrite','total']}};
  let live = dom.window.accumUsageByModel(undefined,knownZero);
  live = dom.window.accumUsageByModel(live,unknown);
  assert.equal(live['partial-fixture'].knownFieldCounts.output,1);
  const mixed = dom.window.renderTokenMatrix([{usageByModel:live}]);
  const table = dom.window.document.createElement('div');table.innerHTML=mixed;
  const values=[...table.querySelector('tbody tr').querySelectorAll('td')].map(e=>e.textContent);
  assert.deepEqual(values.slice(1,6),['0','100','0','0','100'],'one missing request must not replace known zero or positive subtotals with dashes/stars');
  assert.doesNotMatch(mixed, /部分请求|未计价请求/, 'the matrix keeps known values without fallback badges');
  const allUnknown = dom.window.renderTokenMatrix([{usageByModel:dom.window.accumUsageByModel(undefined,unknown)}]);
  table.innerHTML=allUnknown;
  assert.deepEqual([...table.querySelector('tbody tr').querySelectorAll('td')].slice(1,6).map(e=>e.textContent),['—','—','—','—','—'],'unreported fields must not be fabricated as zero');
  assert.equal(dom.window.tokenCountHtml(0,true,true),'0');
  assert.equal(dom.window.tokenCountHtml(100,true,true).includes('*'),false);
  console.log(`PASS ${cases.length} shared usage cases in browser and actual historical Viewer; 9 complete-cost decisions and ${partialCases.length} partial-cost cases in both implementations; known subtotals remain visible without stars or fallback badges`);
} finally { dom.window.close(); }
