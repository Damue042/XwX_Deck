import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, realpath, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { createHash } from 'node:crypto';
import { startNativeRpc } from './rpc-test-session.mjs';
import * as testSupport from './test-support.mjs';

// P-level regression only. All settings, model metadata, native catalogs and
// API destinations belong to the temporary --pilot-root and loopback server.
const root = await mkdtemp(join(await realpath(tmpdir()), 'xwx-reasoning-effort-'));
const records = [], checks = [], sockets = new Set();
const LMH = ['low', 'medium', 'high'];
const catalogCases = [
  { id: 'gemini-3.1-pro-preview', levels: LMH, default: 'medium' },
  { id: 'gemini-4-argon', levels: LMH, default: 'medium' },
  { id: 'gemini-3.8-flash', levels: LMH, default: 'medium' },
  { id: 'gemini-3.6-flash', levels: ['minimal', ...LMH], default: 'medium' },
  { id: 'gemini-3.5-flash-lite', levels: ['minimal', ...LMH], default: 'medium' },
  { id: 'gemini-unknown-reasoning-fixture', levels: [] },
  { id: 'gemini-4-argon-image', levels: [], optionalNative: true },
];
const geminiModels = [...catalogCases.map(row => row.id), 'gemini-2.5-flash'];
const compatibleCases = [
  { id: 'gpt-5.4', levels: ['none', 'low', 'medium', 'high', 'xhigh'], default: 'medium', protocol: '/responses' },
  { id: 'claude-sonnet-4-5', levels: ['low', 'medium', 'high', 'max'], default: 'high', protocol: '/messages' },
];
const send = (res, value, status = 200) => { res.writeHead(status, { 'content-type': 'application/json' }); res.end(JSON.stringify(value)); };
const server = createServer(async (req, res) => {
  try {
    if (req.method === 'GET' && req.url === '/gemini/v1beta/models') {
      send(res, { models: geminiModels.map(id => ({ name: `models/${id}`, supportedGenerationMethods: ['generateContent', 'streamGenerateContent'] })) }); return;
    }
    if (req.method === 'GET' && req.url === '/compatible/v1/models') {
      send(res, { data: compatibleCases.map(row => ({ id: row.id, native_endpoints: [row.protocol] })) }); return;
    }
    let raw = ''; for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const match = req.url.match(/^\/gemini\/v1beta\/models\/([^/]+):generateContent$/);
    assert.ok(match, `Unexpected synthetic path ${req.url}`);
    const model = decodeURIComponent(match[1]);
    records.push({ model, path: req.url, thinkingConfig: body.generationConfig?.thinkingConfig ?? null });
    assert.equal(req.headers['x-goog-api-key'], 'SYNTHETIC-EFFORT-GEMINI');
    assert.equal(req.headers.authorization, undefined);
    assert.equal(body.reasoning, undefined); assert.equal(body.include, undefined);
    assert.notEqual(body.generationConfig?.thinkingConfig?.includeThoughts, true, 'compatibility catalog must not request summaries');
    send(res, { responseId: `effort-${records.length}`, modelVersion: model,
      candidates: [{ index: 0, content: { role: 'model', parts: [{ text: 'effort fixture' }] }, finishReason: 'STOP' }],
      usageMetadata: { promptTokenCount: 2, candidatesTokenCount: 1, totalTokenCount: 3 } });
  } catch (error) { send(res, { error: { code: 500, message: error.message } }, 500); }
});
server.on('connection', socket => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
server.listen(0, '127.0.0.1'); await once(server, 'listening');
const base = `http://127.0.0.1:${server.address().port}`;
const configSource = await readFile(resolve(import.meta.dirname, '../../src-native/src/edition/config.rs'), 'utf8');
const catalogName = configSource.match(/CATALOG_FILE:\s*&str\s*=\s*"([^"\r\n]+)"/)?.[1];
assert.ok(catalogName, 'edition native catalog filename missing');
const menuPath = join(root, 'codex', catalogName), configPath = join(root, 'codex/config.toml');
let app = startNativeRpc(root, [], 25000), live, passed = false, failure;
const pass = name => { checks.push(name); console.log('PASS ' + name); };
const menu = () => readFile(menuPath, 'utf8').then(JSON.parse);
function assertRow(native, item, gemini) {
  const row = native.models.find(row => row.slug === item.id);
  if (!row && item.optionalNative) return; // Excluding a non-coding image model is also safe.
  assert.ok(row, `${item.id} missing from native catalog`);
  assert.deepEqual(row.supported_reasoning_levels.map(level => level.effort), item.levels, item.id);
  if (item.default) assert.equal(row.default_reasoning_level, item.default, item.id);
  else assert.equal(row.default_reasoning_level, undefined, `${item.id} retained a stale default`);
  if (gemini) {
    // Older clients gate the entire selector on this legacy field. The modern
    // summary parameter remains disabled; no upstream summary is requested.
    assert.equal(row.supports_reasoning_summaries, item.levels.length > 0, item.id);
    assert.equal(row.supports_reasoning_summary_parameter, false, item.id);
    assert.equal(row.default_reasoning_summary, 'none', item.id);
  }
}
async function post(model, effort) {
  return fetch(live.localBaseUrl + '/v1/responses', {
    method: 'POST', headers: { 'content-type': 'application/json', 'x-session-id': `effort-${model}-${effort ?? 'omitted'}` },
    body: JSON.stringify({ model, input: 'synthetic effort request', ...(effort === undefined ? {} : { reasoning: { effort, summary: 'none' } }), include: ['output.encrypted_content'] }),
  });
}
async function expectMapping(model, effort, expected) {
  const before = records.length, response = await post(model, effort), raw = await response.text();
  assert.equal(response.status, 200, raw); assert.equal(JSON.parse(raw).status, 'completed');
  assert.equal(records.length, before + 1, 'request retried unexpectedly');
  assert.equal(records.at(-1).model, model);
  assert.deepEqual(records.at(-1).thinkingConfig, expected, `${model}/${effort}`);
}
try {
  const helpers = Object.entries(testSupport).filter(([name, fn]) => /^clearFresh.+Fixture$/.test(name) && typeof fn === 'function');
  assert.equal(helpers.length, 1); await helpers[0][1](app.rpc);
  assert.deepEqual((await app.rpc('getProviders')).connections, []);
  // Models.dev/native template are client capability sources. This does not
  // mistake providerCapabilities audit fields for client defaults.
  const referenceRows = [...geminiModels.map(id => ({ modelId: id, canonicalModelId: id,
    capability: { reasoning: true, levels: ['none', 'minimal', ...LMH, 'xhigh'], defaultLevel: catalogCases.find(row => row.id === id)?.default ?? 'none' } })),
    ...compatibleCases.map(row => ({ modelId: row.id, canonicalModelId: row.id,
      capability: { reasoning: true, levels: row.levels, defaultLevel: row.default } }))];
  await writeFile(join(root, 'model-capabilities-cache.json'), JSON.stringify({ version: 1, modelsDev: referenceRows }));
  await mkdir(join(root, 'codex'), { recursive: true });
  await writeFile(join(root, 'codex/models_cache.json'), JSON.stringify({ models: [
    ...catalogCases.map(row => ({ slug: row.id, supported_reasoning_levels: [{ effort: 'none' }, { effort: 'xhigh' }], default_reasoning_level: 'none', supports_reasoning_summaries: row.levels.length === 0, supports_reasoning_summary_parameter: true })),
    ...compatibleCases.map(row => ({ slug: row.id, supported_reasoning_levels: row.levels.map(effort => ({ effort })), default_reasoning_level: row.default })),
  ] }));
  const registry = await app.rpc('saveProvider', { displayName: 'Native effort fixture', adapter: 'gemini', codexApiFormat: 'gemini', baseUrl: base + '/gemini/v1beta', bearerToken: 'SYNTHETIC-EFFORT-GEMINI', codexModel: 'gemini-4-argon' });
  const gemini = registry.connections.find(provider => provider.displayName === 'Native effort fixture'); assert.ok(gemini);
  await app.rpc('switchClientProvider', { client: 'codex', providerId: gemini.id });
  const catalog = await app.rpc('fetchProviderModels', { providerId: gemini.id, refresh: true });
  for (const item of catalogCases) assert.deepEqual(catalog.find(row => row.id === item.id)?.reasoningLevels, item.levels, `${item.id} panel levels`);
  live = await app.rpc('toggleTracing', true);
  for (const item of catalogCases) assertRow(await menu(), item, true);
  pass('Gemini known models expose only mapped effort tiers; unknown/image clear stale tiers and defaults in panel and native catalogs');
  pass('legacy effort selector compatibility is enabled only for known tiers while modern summary controls remain disabled');

  for (const model of ['gemini-3.1-pro-preview', 'gemini-4-argon']) {
    for (const effort of LMH) await expectMapping(model, effort, { thinkingLevel: effort.toUpperCase() });
    pass(`${model} low/medium/high produce distinct uppercase native thinkingLevel values`);
  }
  for (const [effort, thinkingBudget] of [['low', 1024], ['medium', 8192], ['high', 24576]]) await expectMapping('gemini-2.5-flash', effort, { thinkingBudget });
  pass('Gemini 2.5 low/medium/high preserve distinct documented numeric budgets');
  for (const [model, effort] of [['gemini-3.8-flash', 'low'], ['gemini-3.6-flash', 'minimal'], ['gemini-3.5-flash-lite', 'minimal']]) await expectMapping(model, effort, { thinkingLevel: effort.toUpperCase() });
  pass('additional explicitly mapped Flash families use their documented level enum');
  for (const [model, effort] of [['gemini-4-argon', 'xhigh'], ['gemini-3.1-pro-preview', 'none'], ['gemini-unknown-reasoning-fixture', 'high'], ['gemini-4-argon-image', 'high']]) {
    const before = records.length, response = await post(model, effort), raw = await response.text();
    assert.equal(response.status, 400, `${model}/${effort}: ${raw}`); assert.equal(records.length, before, 'unsupported effort reached upstream');
  }
  pass('unsupported tier and unknown/image models fail before upstream without silent downgrade');
  await expectMapping('gemini-unknown-reasoning-fixture', undefined, null);
  pass('an unknown model can omit unsupported effort without inventing a native thinking control');

  await app.rpc('toggleTracing', false);
  await app.rpc('updateCodexConfig', { expectedProviderId: gemini.id, compatibleModel: 'gemini-3.1-pro-preview' });
  await app.stop();
  const original = await readFile(configPath, 'utf8');
  const configured = /^model_reasoning_effort\s*=/m.test(original)
    ? original.replace(/^model_reasoning_effort\s*=.*$/m, 'model_reasoning_effort = "high"')
    : 'model_reasoning_effort = "high"\n' + original;
  await writeFile(configPath, configured);
  app = startNativeRpc(root, [], 25000);
  const cached = await app.rpc('fetchProviderModels', { providerId: gemini.id, refresh: false });
  assert.deepEqual(cached.find(row => row.id === 'gemini-4-argon').reasoningLevels, LMH);
  assert.equal((await app.rpc('getProviders')).connections.find(row => row.id === gemini.id).codexModel, 'gemini-3.1-pro-preview');
  live = await app.rpc('toggleTracing', true);
  assertRow(await menu(), catalogCases[0], true);
  assert.match(await readFile(configPath, 'utf8'), /^model_reasoning_effort\s*=\s*"high"/m);
  pass('restart and cached publication retain mapped tiers, selected model and the isolated client effort preference');

  const others = await app.rpc('saveProvider', { displayName: 'Existing protocol efforts fixture', adapter: 'auto', codexApiFormat: 'responses', baseUrl: base + '/compatible/v1', bearerToken: 'SYNTHETIC-COMPATIBLE-EFFORT', codexModel: compatibleCases[0].id });
  const compatible = others.connections.find(row => row.displayName === 'Existing protocol efforts fixture');
  await app.rpc('switchClientProvider', { client: 'codex', providerId: compatible.id });
  const existing = await app.rpc('fetchProviderModels', { providerId: compatible.id, refresh: true });
  for (const item of compatibleCases) assert.deepEqual(existing.find(row => row.id === item.id).reasoningLevels, item.levels, item.id);
  for (const item of compatibleCases) assertRow(await menu(), item, false);
  pass('existing GPT and Claude multi-level capability defaults remain intact');
  await app.rpc('switchClientProvider', { client: 'codex', providerId: gemini.id });
  await app.rpc('fetchProviderModels', { providerId: gemini.id, refresh: false });
  assertRow(await menu(), catalogCases[1], true);
  assert.match(await readFile(configPath, 'utf8'), /^model_reasoning_effort\s*=\s*"high"/m);
  pass('switching away and back preserves Gemini tier publication and the saved client preference');
  await app.stop(); passed = true;
} catch (error) { failure = { message: error.message, stack: error.stack }; throw error; }
finally {
  try { await app.stop(); } finally {
    for (const socket of sockets) socket.destroy(); await new Promise(resolve => server.close(resolve));
    const bytes = await readFile(testSupport.nativeTestBinary).catch(() => null);
    const receipt = { checkedUtc: new Date().toISOString(), passed, level: 'P', checks, failure, sandbox: root,
      binary: testSupport.nativeTestBinary, binarySha256: bytes ? createHash('sha256').update(bytes).digest('hex') : null,
      requests: records.length, records, normalApplicationStarted: false, realConfigurationChanged: false, realApiCalled: false,
      notCovered: ['real model service', 'native Codex effort selector UI', 'actual CLI consumption'] };
    await writeFile(join(root, 'reasoning-effort-receipt.json'), JSON.stringify(receipt, null, 2) + '\n');
    console.log(JSON.stringify(receipt));
  }
}
