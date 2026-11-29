import assert from 'node:assert/strict';
import { mkdtemp, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { createInterface } from 'node:readline';
import { once } from 'node:events';
import { nativeTestBinary } from './test-support.mjs';

const root = await mkdtemp(join(await realpath(tmpdir()), 'xwx-auto-safeguards-'));
const calls = [];
const results = [{ type: 'dangerous_tool_use', fixture: 'opaque upstream result' }];
const upstream = createServer(async (req, res) => {
  if (req.url.endsWith('/models')) { res.end(JSON.stringify({ data: [] })); return; }
  let raw = ''; for await (const chunk of req) raw += chunk;
  const body = JSON.parse(raw); calls.push({ body, beta: req.headers['anthropic-beta'] });
  const message = { id: 'msg-fixture', type: 'message', role: 'assistant', model: body.model, content: [{ type: 'text', text: 'fixture' }], stop_reason: 'end_turn', usage: { input_tokens: 1, output_tokens: 1 }, safeguard_results: results };
  if (body.stream) {
    res.writeHead(200, { 'content-type': 'text/event-stream' });
    res.end(`event: message_start\ndata: ${JSON.stringify({ type: 'message_start', message: { ...message, content: [] } })}\n\nevent: message_delta\ndata: ${JSON.stringify({ type: 'message_delta', delta: { stop_reason: 'end_turn', safeguard_results: results }, usage: { output_tokens: 1 } })}\n\nevent: message_stop\ndata: {"type":"message_stop"}\n\n`);
  } else { res.setHeader('content-type', 'application/json'); res.end(JSON.stringify(message)); }
});
await new Promise(resolve => upstream.listen(0, '127.0.0.1', resolve));
const child = spawn(nativeTestBinary, ['--rpc', '--pilot-root', root], { stdio: ['pipe', 'pipe', 'inherit'] });
const queue = [];
createInterface({ input: child.stdout }).on('line', line => queue.shift()?.(JSON.parse(line)));
async function rpc(method, ...args) {
  const result = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(Error(`timeout ${method}`)), 20000);
    queue.push(value => { clearTimeout(timer); resolve(value); });
    child.stdin.write(JSON.stringify({ method, args }) + '\n');
  });
  assert.equal(result.ok, true, result.error); return result.result;
}
try {
  for (const adapter of ['responses', 'chat-completions', 'gemini', 'anthropic-messages']) {
    const id = 'Safeguards_' + adapter.replaceAll('-', '_');
    await rpc('saveProvider', { displayName: id, baseUrl: `http://127.0.0.1:${upstream.address().port}/v1`, bearerToken: 'fixture', adapter, codexModel: 'fixture-model' });
    await rpc('switchClientProvider', { client: 'claude', providerId: id });
    await rpc('updateClaudeModels', { sonnet: 'fixture-model' });
    const state = await rpc('toggleTracing', true);
    for (const stream of [false, true]) {
      const before = calls.length;
      const safeguards = [{ type: 'dangerous_tool_use' }];
      const response = await fetch(state.localBaseUrl + '/v1/messages', { method: 'POST', headers: { 'content-type': 'application/json', 'anthropic-beta': 'dangerous-tool-use-2026-09-03', 'x-session-id': 'safeguard-fixture' }, body: JSON.stringify({ model: 'sonnet', messages: [{ role: 'user', content: 'fixture' }], max_tokens: 32, safeguards, stream }) });
      const text = await response.text();
      if (adapter === 'anthropic-messages') {
        assert.equal(response.status, 200, text);
        assert.equal(calls.length, before + 1);
        assert.deepEqual(calls.at(-1).body.safeguards, safeguards);
        assert.equal(calls.at(-1).beta, 'dangerous-tool-use-2026-09-03');
        if (stream) assert.ok(text.includes(JSON.stringify(results)));
        else assert.deepEqual(JSON.parse(text).safeguard_results, results);
      } else {
        assert.equal(response.status, 400, text);
        assert.equal(JSON.parse(text).type, 'error');
        assert.match(JSON.parse(text).error.message, /safeguards/);
        assert.match(JSON.parse(text).error.message, /Messages/);
        assert.equal(calls.length, before, 'unsupported review must not reach the upstream');
      }
      console.log(`PASS ${adapter} stream=${stream}`);
    }
    await rpc('toggleTracing', false);
  }
  child.stdin.end(); const [code] = await once(child, 'exit'); assert.equal(code, 0);
} finally {
  if (child.exitCode === null) { child.kill(); await once(child, 'exit'); }
  await new Promise(resolve => upstream.close(resolve));
  await rm(root, { recursive: true, force: true });
}
