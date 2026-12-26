// P: real Gateway process, disposable client homes and a controlled local upstream.
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, realpath, readFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { startNativeRpc } from './rpc-test-session.mjs';

const root = await mkdtemp(join(await realpath(tmpdir()), 'xwx-cache-timeout-'));
const calls = [], sockets = new Set(), checks = [];
const pass = name => { checks.push(name); console.log('PASS ' + name); };
let mode = 'cache', state, app;
const server = createServer(async (req, res) => {
  if (req.url.endsWith('/models')) {
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ data: [{ id: 'claude-opus-5-5' }] })); return;
  }
  let raw = ''; for await (const chunk of req) raw += chunk;
  const body = JSON.parse(raw); calls.push(body);
  if (mode === 'hold') return;
  if (mode === 'slow') await new Promise(resolve => setTimeout(resolve, 92000));
  const read = calls.length === 1 ? 0 : 100;
  res.setHeader('content-type', 'application/json');
  res.end(JSON.stringify({ id: 'cache-' + calls.length, type: 'message', model: body.model, role: 'assistant',
    content: [{ type: 'text', text: 'ok' }], stop_reason: 'end_turn',
    usage: { input_tokens: 2, cache_read_input_tokens: read, cache_creation_input_tokens: read ? 0 : 100, output_tokens: 5 } }));
});
server.on('connection', socket => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
server.listen(0, '127.0.0.1'); await once(server, 'listening');
const base = `http://127.0.0.1:${server.address().port}`;
const post = (body, path = '/responses') => fetch(state.localBaseUrl + path, { method: 'POST',
  headers: { 'content-type': 'application/json', 'x-codex-thread-id': 'cache-timeout-thread' }, body: JSON.stringify(body) });
async function rows() {
  const index = JSON.parse(await readFile(join(root, 'traces/index.json'), 'utf8'));
  return (await Promise.all(index.sessions.map(async s => (await readFile(s.jsonlPath, 'utf8')).trim().split('\n').filter(Boolean).map(JSON.parse)))).flat();
}
try {
  app = startNativeRpc(root);
  await app.rpc('getState');
  await app.rpc('updateCodexEnhancements', { preserveOfficialLogin: false });
  await app.rpc('saveProvider', { id: 'cache-test', displayName: 'Cache fixture', adapter: 'anthropic-messages',
    baseUrl: base + '/v1', bearerToken: 'SYNTHETIC-KEY', codexModel: 'claude-opus-5-5' });
  await app.rpc('switchClientProvider', { client: 'codex', providerId: 'cache-test' });
  state = await app.rpc('toggleTracing', true);
  const request = { model: 'claude-opus-5-5', instructions: 'stable instructions',
    tools: [{ type: 'function', name: 'read', parameters: { type: 'object' } }], input: [{ role: 'user', content: 'first' }] };
  for (let turn = 0; turn < 2; turn++) {
    const response = await post(request); assert.equal(response.status, 200, await response.clone().text());
    const result = await response.json(); assert.equal(result.status, 'completed');
    assert.deepEqual(calls.at(-1).tools[0].cache_control, { type: 'ephemeral' });
    assert.deepEqual(calls.at(-1).system[0].cache_control, { type: 'ephemeral' });
    assert.deepEqual(calls.at(-1).messages.at(-1).content.at(-1).cache_control, { type: 'ephemeral' });
    assert.equal(result.usage.input_tokens, 102);
    request.input.push({ role: 'assistant', content: 'ok' }, { role: 'user', content: 'continue' });
  }
  const captured = await rows();
  assert.deepEqual(captured.map(r => r.usage.cacheReadTokens), [0, 100]);
  assert.deepEqual(captured.map(r => r.usage.cacheCreationTokens), [100, 0]);
  assert.deepEqual(calls[0].tools, calls[1].tools);
  assert.deepEqual(calls[0].system, calls[1].system);
  pass('translated Messages cache markers and additive cache usage survive two Gateway turns');

  if (process.env.XWX_VERIFY_LONG_UPSTREAM === '1') {
    mode = 'slow'; const before = Date.now(), count = calls.length;
    const response = await post(request); assert.equal(response.status, 200, await response.clone().text());
    assert.equal((await response.json()).status, 'completed');
    assert.ok(Date.now() - before >= 92000); assert.equal(calls.length, count + 1);
    pass('first response after 92 seconds succeeds once without the old 90-second cutoff');
  }

  for (const [wire, model] of [['anthropic-messages', 'claude-opus-5-5'], ['gemini', 'gemini-4-argon'], ['chat-completions', 'fixture-chat']]) {
    await app.rpc('saveProvider', { id: 'hold-' + wire, displayName: wire, adapter: wire,
      baseUrl: base + (wire === 'gemini' ? '/v1beta' : '/v1'), bearerToken: 'SYNTHETIC-KEY', codexModel: model });
    await app.rpc('switchClientProvider', { client: 'codex', providerId: 'hold-' + wire });
    state = await app.rpc('toggleTracing', true);
    mode = 'hold'; const count = calls.length;
    const pending = post({ model, input: 'cancel before headers' });
    for (let n = 0; calls.length === count && n < 200; n++) await new Promise(resolve => setTimeout(resolve, 10));
    assert.equal(calls.length, count + 1);
    const started = Date.now(), stopped = await app.rpc('toggleTracing', false);
    assert.equal(stopped.tracingEnabled, false); assert.equal(stopped.waitingTools, 0);
    const response = await pending; assert.equal(response.status, 503); const actualError = await response.json();
    assert.ok(Date.now() - started < 3000, 'stopping must cancel the header wait');
    assert.equal(calls.length, count + 1, 'cancelled requests must not replay');
    await assert.rejects(fetch(state.localBaseUrl + '/models'));
    const failed = (await rows()).at(-1);
    assert.equal(failed.response.statusCode, 503);
    assert.deepEqual(failed.response.body, actualError, 'Trace must retain the exact error sent to the client');
    assert.match(failed.error, /Trace 已关闭|Trace was turned off/);
    assert.ok(failed.usage.inputTotalTokens == null);
    assert.ok(failed.costSnapshot.knownCostUsd == null, 'failure without usage must not be priced as zero');
    pass(wire + ': pre-response cancellation is recorded and releases the listener without replay');
  }
  mode = 'cache';
  await app.rpc('switchClientProvider', { client: 'codex', providerId: 'cache-test' });
  state = await app.rpc('toggleTracing', true);
  const continued = await post(request); assert.equal(continued.status, 200); assert.equal((await continued.json()).status, 'completed');
  await app.rpc('toggleTracing', false);
  pass('requests work again after cancelled waits');
  console.log(JSON.stringify({ level: 'P', passed: true, checks, realApiCalled: false }));
} finally {
  await app?.stop();
  for (const socket of sockets) socket.destroy();
  await new Promise(resolve => server.close(resolve));
  await rm(root, { recursive: true, force: true });
}
