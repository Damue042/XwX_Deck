// P: exercise the production Gateway with disposable configuration and local upstreams.
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, realpath, writeFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { startNativeRpc } from './rpc-test-session.mjs';

const root = await mkdtemp(join(await realpath(tmpdir()), 'xwx-output-budget-'));
const models = { messages: 'claude-opus-5-5', gemini: 'gemini-4-argon', chat: 'budget-chat' };
const limits = { messages: 128000, gemini: 65536, chat: 32768 };
const calls = [], checks = [];
const pass = name => { checks.push(name); console.log('PASS ' + name); };
let sequence = 0, app;
const server = createServer(async (req, res) => {
  if (req.url.endsWith('/models')) {
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ data: Object.values(models).map(id => ({ id })) }));
    return;
  }
  let raw = ''; for await (const chunk of req) raw += chunk;
  const body = JSON.parse(raw);
  const wire = req.url.startsWith('/gemini/') ? 'gemini' : req.url.endsWith('/messages') ? 'messages' : 'chat';
  const limit = wire === 'gemini' ? body.generationConfig?.maxOutputTokens : body.max_tokens;
  const model = wire === 'gemini' ? models.gemini : body.model;
  const partial = limit !== undefined && limit < 12000;
  const output = partial ? 'partial answer' : 'long thinking completed';
  calls.push({ wire, body, limit });
  res.setHeader('content-type', body.stream || req.url.includes('streamGenerateContent') ? 'text/event-stream' : 'application/json');
  const event = value => res.write(`data: ${JSON.stringify(value)}\n\n`);
  const id = `budget-${++sequence}`;
  if (wire === 'gemini') {
    const value = { responseId: id, modelVersion: model, candidates: [{ content: { role: 'model', parts: [{ text: output }] }, finishReason: partial ? 'MAX_TOKENS' : 'STOP' }],
      usageMetadata: { promptTokenCount: 10, candidatesTokenCount: 3000, thoughtsTokenCount: 9000, totalTokenCount: 12010 } };
    if (req.url.includes('streamGenerateContent')) { event(value); res.end(); }
    else res.end(JSON.stringify(value));
  } else if (wire === 'messages') {
    const usage = { input_tokens: 10, output_tokens: partial ? limit : 12000 };
    if (body.stream) {
      event({ type: 'message_start', message: { id, model, role: 'assistant', content: [], usage: { input_tokens: 10, output_tokens: 0 } } });
      event({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } });
      event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: output } });
      event({ type: 'content_block_stop', index: 0 });
      event({ type: 'message_delta', delta: { stop_reason: partial ? 'max_tokens' : 'end_turn' }, usage });
      event({ type: 'message_stop' }); res.end();
    } else res.end(JSON.stringify({ id, model, type: 'message', role: 'assistant', content: [{ type: 'text', text: output }], stop_reason: partial ? 'max_tokens' : 'end_turn', usage }));
  } else {
    const usage = { prompt_tokens: 10, completion_tokens: partial ? limit : 12000, total_tokens: 12010 };
    if (body.stream) {
      event({ id, model, choices: [{ index: 0, delta: { content: output }, finish_reason: null }] });
      event({ id, model, choices: [{ index: 0, delta: {}, finish_reason: partial ? 'length' : 'stop' }], usage });
      res.end('data: [DONE]\n\n');
    } else res.end(JSON.stringify({ id, model, choices: [{ message: { role: 'assistant', content: output }, finish_reason: partial ? 'length' : 'stop' }], usage }));
  }
});
server.listen(0, '127.0.0.1'); await once(server, 'listening');
const base = `http://127.0.0.1:${server.address().port}`;
try {
  app = startNativeRpc(root);
  await app.rpc('getState');
  // The current reference exists before any provider catalog has been fetched.
  await writeFile(join(root, 'model-capabilities-cache.json'), JSON.stringify({ version: 1, modelsDev: Object.entries(models).map(([wire, modelId]) => ({
    modelId, canonicalModelId: `fixture/${modelId}`, aliases: [modelId], referencePriority: 0,
    capability: { maxOutputTokens: limits[wire], contextWindow: 1000000, reasoning: true },
  })) }));
  await app.rpc('updateCodexEnhancements', { preserveOfficialLogin: false });
  for (const [wire, model] of Object.entries(models)) {
    await app.rpc('saveProvider', { id: `budget-${wire}`, displayName: `Budget ${wire}`, adapter: wire === 'messages' ? 'anthropic-messages' : wire === 'chat' ? 'chat-completions' : 'gemini',
      baseUrl: wire === 'gemini' ? `${base}/gemini/v1beta` : `${base}/v1`, bearerToken: 'SYNTHETIC-BUDGET',
      codexApiFormat: wire === 'messages' ? 'anthropic-messages' : 'chat-completions', codexModel: model, claudeModels: { sonnet: model } });
  }
  let state = await app.rpc('toggleTracing', true);
  const post = (body, path = '/v1/responses') => fetch(state.localBaseUrl + path, {
    method: 'POST', headers: { 'content-type': 'application/json', 'x-codex-thread-id': `budget-thread-${sequence}` }, body: JSON.stringify(body),
  });
  for (const [wire, model] of Object.entries(models)) {
    await app.rpc('switchClientProvider', { client: 'codex', providerId: `budget-${wire}` });
    state = await app.rpc('getState');
    for (const stream of [false, true]) {
      const response = await post({ model, input: 'complete the task after long thinking', reasoning: { effort: 'high' }, stream });
      assert.equal(response.status, 200, await response.clone().text());
      if (stream) {
        const raw = await response.text();
        assert.match(raw, /response.completed/);
        assert.doesNotMatch(raw, /response.incomplete/);
      } else assert.equal((await response.json()).status, 'completed');
      assert.equal(calls.at(-1).limit, limits[wire]);
    }
    pass(`${wire}: JSON and SSE use the reference output limit before a catalog refresh`);
    for (const stream of [false, true]) {
      const count = calls.length;
      const response = await post({ model, input: 'explicit short ceiling', max_output_tokens: 64, stream });
      assert.equal(response.status, 200, await response.clone().text());
      if (stream) {
        const raw = await response.text();
        assert.match(raw, /response.incomplete/); assert.doesNotMatch(raw, /response.completed/);
      } else {
        const value = await response.json();
        assert.equal(value.status, 'incomplete'); assert.equal(value.incomplete_details.reason, 'max_output_tokens');
      }
      assert.equal(calls.at(-1).limit, 64);
      assert.equal(calls.length, count + 1, 'a truncated response must not replay the request');
    }
    pass(`${wire}: an explicit ceiling and true truncation survive conversion without replay`);
    const compact = await post({ model, input: [{ role: 'user', content: 'summarize the completed work' }] }, '/v1/responses/compact');
    assert.equal(compact.status, 200, await compact.clone().text());
    assert.equal((await compact.json()).object, 'response.compaction');
    assert.equal(calls.at(-1).limit, limits[wire]);
    assert.equal(calls.at(-1).body.tools?.length ?? 0, 0);
    if (wire === 'messages') assert.equal(calls.at(-1).body.output_config.effort, 'low');
    if (wire === 'gemini') assert.equal(calls.at(-1).body.generationConfig.thinkingConfig.thinkingLevel, 'LOW');
    pass(`${wire}: compaction keeps a full generation budget and uses low thinking effort`);
  }
  await app.rpc('switchClientProvider', { client: 'claude', providerId: 'budget-gemini' });
  state = await app.rpc('getState');
  const claude = await post({ model: 'sonnet', max_tokens: 128, messages: [{ role: 'user', content: 'short explicit Claude request' }] }, '/v1/messages');
  assert.equal(claude.status, 200, await claude.clone().text());
  assert.equal((await claude.json()).stop_reason, 'max_tokens');
  assert.equal(calls.at(-1).limit, 128);
  pass('Claude Messages ingress keeps the client output ceiling when converted to Gemini');
  const stopped = await app.rpc('toggleTracing', false);
  assert.equal(stopped.tracingEnabled, false);
  assert.equal(stopped.waitingTools, 0);
  await app.stop(); app = null;
  console.log(JSON.stringify({ level: 'P', passed: true, checks, requests: calls.length, realApiCalled: false }));
} finally {
  await app?.stop();
  await new Promise(resolve => server.close(resolve));
  await rm(root, { recursive: true, force: true });
}
