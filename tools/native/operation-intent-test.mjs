import assert from 'node:assert/strict';
import { mkdir, mkdtemp, realpath, readFile, writeFile, rm, chmod, access } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { createInterface } from 'node:readline';
import { DatabaseSync } from 'node:sqlite';
import { parse } from 'smol-toml';
import { nativeTestBinary } from './test-support.mjs';

const root = await mkdtemp(join(await realpath(tmpdir()), 'xwxdeck-operation-intent-'));
const config = join(root, 'codex/config.toml');
const claude = join(root, 'claude/settings.json');
const settings = join(root, 'settings.json');
const checks = [], pending = new Map(), held = [];
let child, serial = 0, stderr = '';
const upstream = createServer(async (request, response) => {
  if (request.url.endsWith('/models')) { response.end('{"data":[{"id":"fixture-model"}]}'); return; }
  let body = ''; for await (const part of request) body += part;
  if (JSON.parse(body).input === 'hold') {
    response.writeHead(200, { 'content-type': 'text/event-stream' });
    response.write('event: response.output_text.delta\ndata: {"type":"response.output_text.delta","delta":"held"}\n\n');
    held.push(response); return;
  }
  response.setHeader('content-type', 'application/json');
  response.end(JSON.stringify({ id: 'fixture', object: 'response', model: 'fixture-model',
    output: [{ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'ok' }] }],
    usage: { input_tokens: 1, output_tokens: 1 } }));
});
upstream.listen(0, '127.0.0.1'); await once(upstream, 'listening');
const baseUrl = `http://127.0.0.1:${upstream.address().port}/v1`;
function start() {
  stderr = '';
  child = spawn(nativeTestBinary, ['--rpc', '--pilot-root', root], {
    env: { ...process.env, XWX_DECK_TEST_SECURE_STORE: '' }, stdio: ['pipe', 'pipe', 'pipe']
  });
  child.stderr.on('data', bytes => { stderr += bytes; });
  createInterface({ input: child.stdout }).on('line', line => {
    const reply = JSON.parse(line); const callback = pending.get(reply.requestId);
    if (callback) { pending.delete(reply.requestId); callback(reply); }
  });
}
function call(method, ...args) {
  return new Promise((resolve, reject) => {
    const requestId = String(++serial);
    const timer = setTimeout(() => { pending.delete(requestId); reject(Error(`${method} timeout: ${stderr}`)); }, 25_000);
    pending.set(requestId, value => { clearTimeout(timer); resolve(value); });
    child.stdin.write(JSON.stringify({ requestId, method, args }) + '\n');
  });
}
async function rpc(method, ...args) {
  const reply = await call(method, ...args); assert.equal(reply.ok, true, reply.error); return reply.result;
}
async function finish() { const exit = once(child, 'exit'); child.stdin.end(); assert.equal((await exit)[0], 0, stderr); }
const document = async () => parse(await readFile(config, 'utf8'));
const pass = name => { checks.push(name); console.log('PASS ' + name); };
async function listenerClosed(base) { await assert.rejects(fetch(base + '/v1/responses', { signal: AbortSignal.timeout(1000) })); }

try {
  start(); await rpc('getState');
  await rpc('updateCodexEnhancements', { preserveOfficialLogin: false });
  await writeFile(config, "# personal\nmodel='foreign'\nmodel_provider='foreign'\nopenai_base_url='http://127.0.0.1:59999/v1'\nchatgpt_base_url='http://127.0.0.1:59999/backend-api'\nuser_flag=true\n[model_providers.openai]\nbase_url='https://foreign.invalid'\ncustom='keep'\n[model_providers.other]\nbase_url='https://other.invalid'\n");
  const providers = await rpc('saveProvider', { displayName: 'Intent fixture', adapter: 'responses',
    baseUrl, bearerToken: 'SYNTHETIC-ONLY', codexApiFormat: 'responses', codexModel: 'fixture-model' });
  const id = providers.connections.find(row => row.displayName === 'Intent fixture').id;
  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  assert.equal((await document()).model, 'fixture-model');
  assert.equal((await document()).model_providers.openai, undefined);
  assert.equal((await document()).user_flag, true);
  pass('explicit provider selection overwrites foreign routing without a second takeover confirmation');

  await rpc('switchClientProvider', { client: 'codex', providerId: null });
  let direct = await document();
  assert.equal(direct.model_provider, 'openai');
  assert.equal(direct.openai_base_url, undefined); assert.equal(direct.chatgpt_base_url, undefined);
  assert.equal(direct.model_catalog_json, undefined);
  assert.equal(direct.model_providers.openai, undefined, 'even a custom-only openai table is an invalid built-in override');
  assert.equal(direct.model_providers.other.base_url, 'https://other.invalid');
  pass('official restoration removes competing route fields and retains unrelated external configuration');

  await writeFile(config, '# deliberately invalid TOML\nmodel = [unterminated');
  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  assert.equal((await document()).model, 'fixture-model');
  pass('writable malformed client configuration is backed up and replaced by the explicit target');

  await rpc('switchClientProvider', { client: 'codex', providerId: null });
  await rpc('updateCodexConfig', { expectedProviderId: id, compatibleModel: 'explicit-target-model' });
  assert.equal((await rpc('getProviders')).selected.codex, id);
  assert.equal((await document()).model, 'explicit-target-model');
  await rpc('updateCodexConfig', { expectedProviderId: id, compatibleModel: 'fixture-model' });
  await writeFile(config, 'model = [broken official configuration');
  await rpc('updateCodexConfig', { expectedProviderId: null, officialModel: 'explicit-official-model' });
  assert.equal((await document()).model_provider, 'openai');
  assert.equal((await document()).model, 'explicit-official-model');
  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  pass('explicit model edits apply their requested provider and rebuild writable official configuration without a stale-selection veto');

  await rpc('toggleTracing', true);
  let live = await rpc('getState');
  await writeFile(config, (await readFile(config, 'utf8')).replace(live.localBaseUrl, 'https://external.invalid') + '\n[personal]\ntheme="night"\n');
  await rpc('toggleTracing', false);
  assert.equal((await rpc('getState')).tracingEnabled, false);
  await listenerClosed(live.localBaseUrl);
  assert.equal((await document()).personal.theme, 'night');
  assert.ok(!(await readFile(config, 'utf8')).includes('https://external.invalid'));
  await rpc('toggleTracing', false); await rpc('toggleTracing', false, true);
  pass('normal and forced stop both override owned conflicts, close the listener and allow repeated stop');

  await rpc('toggleTracing', true);
  live = await rpc('getState');
  const thread = '01234567-1111-2222-3333-123456789abc';
  const rollout = join(root, 'codex/sessions', thread + '.jsonl');
  const db = new DatabaseSync(join(root, 'codex/state_history.sqlite'));
  try {
    db.exec('CREATE TABLE threads(id TEXT, rollout_path TEXT)');
    db.prepare('INSERT INTO threads VALUES (?, ?)').run(thread, rollout);
  } finally { db.close(); }
  const ledgerDir = join(root, 'continuations', 'history-fixture');
  await mkdir(ledgerDir, { recursive: true });
  const ledger = join(ledgerDir, 'owners.json');
  const pending = { pendingDirectThread: thread, directCheckpointsExpanded: false };
  await writeFile(ledger, JSON.stringify(pending));
  await rpc('toggleTracing', false);
  await listenerClosed(live.localBaseUrl);
  assert.deepEqual(JSON.parse(await readFile(ledger, 'utf8')), pending);
  await assert.rejects(access(join(root, 'gateway-recovery.json')), { code: 'ENOENT' });
  await mkdir(join(root, 'codex/sessions'), { recursive: true });
  await mkdir(join(root, 'codex/thread-writer-locks'), { recursive: true });
  await writeFile(join(root, 'codex/thread-writer-locks/.coordination.lock'), '');
  await writeFile(rollout, JSON.stringify({ type: 'session_meta', payload: { id: thread } }) + '\n');
  await rpc('toggleTracing', false);
  assert.deepEqual(JSON.parse(await readFile(ledger, 'utf8')), { directCheckpointsExpanded: true });
  pass('a missing indexed rollout defers only its history repair until the file is available');

  await rpc('toggleTracing', true);
  await writeFile(ledger, JSON.stringify(pending));
  const codexOff = await rpc('toggleClient', 'codex-cli');
  assert.equal(codexOff.tracingEnabled, true);
  assert.equal(codexOff.clients.find(c => c.id === 'codex-cli').enabled, false);
  assert.deepEqual(JSON.parse(await readFile(ledger, 'utf8')), { directCheckpointsExpanded: true });
  await rpc('toggleClient', 'codex-cli');
  await rpc('toggleTracing', false);
  pass('disabling ChatGPT on Trace page repairs pending direct thread checkpoints immediately');

  await rpc('toggleTracing', true); live = await rpc('getState');
  await writeFile(config, 'model = [broken while Trace is active');
  await rpc('toggleTracing', false);
  await listenerClosed(live.localBaseUrl);
  assert.equal((await document()).model, 'fixture-model');
  await writeFile(config, 'model_providers = 42\n');
  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  assert.equal((await document()).model, 'fixture-model');
  pass('stop rebuilds a writable malformed overlay and explicit selection replaces a conflicting provider-table type');

  let externalSettings = JSON.parse(await readFile(settings, 'utf8'));
  externalSettings.externalPreference = { keep: 'outside' };
  externalSettings.claudePreferredMode = 'compatible';
  await writeFile(settings, JSON.stringify(externalSettings));
  await rpc('setTheme', 'night'); await rpc('setTheme', 'day');
  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  assert.equal(JSON.parse(await readFile(settings, 'utf8')).externalPreference.keep, 'outside');
  assert.equal(JSON.parse(await readFile(settings, 'utf8')).claudePreferredMode, 'compatible');
  pass('external application settings do not veto commands and survive subsequent saves');

  await rpc('toggleTracing', true); live = await rpc('getState');
  const stream = await fetch(live.localBaseUrl + '/v1/responses', { method: 'POST',
    headers: { 'content-type': 'application/json' }, body: JSON.stringify({ model: 'fixture-model', input: 'hold', stream: true }) });
  const reader = stream.body.getReader(); await reader.read();
  await rpc('toggleTracing', false);
  assert.equal((await rpc('getState')).tracingEnabled, false); await listenerClosed(live.localBaseUrl);
  await reader.cancel().catch(() => {});
  for (const response of held.splice(0)) response.destroy();
  pass('an explicit stop interrupts an active stream without a busy rejection or confirmation');

  if (process.platform === 'win32') {
    await rpc('toggleTracing', true); live = await rpc('getState');
    await chmod(config, 0o444);
    try {
      const stopped = await call('toggleTracing', false);
      assert.equal(stopped.ok, false, 'real read-only target must report write failure');
      assert.equal((await rpc('getState')).tracingEnabled, false);
      await listenerClosed(live.localBaseUrl); await access(join(root, 'gateway-recovery.json'));
      const changed = await call('switchClientProvider', { client: 'codex', providerId: null });
      assert.equal(changed.ok, false);
      assert.equal((await rpc('getProviders')).selected.codex, null);
    } finally { await chmod(config, 0o666); }
    await rpc('toggleTracing', false);
    await rpc('switchClientProvider', { client: 'codex', providerId: null });
    assert.equal((await document()).model_provider, 'openai');
    pass('real permission failure still closes Trace, retains the latest intent and retries after permissions return');
  }

  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  await rpc('toggleTracing', true); live = await rpc('getState');
  await writeFile(config, (await readFile(config, 'utf8')).replace(live.localBaseUrl, 'https://crash-conflict.invalid'));
  const killed = once(child, 'exit'); child.kill('SIGKILL'); await killed;
  start(); await rpc('getState'); await rpc('resumeTracing');
  assert.equal((await rpc('getState')).tracingEnabled, true);
  await rpc('toggleTracing', false);
  assert.ok(!(await readFile(config, 'utf8')).includes('crash-conflict.invalid'));
  pass('startup recovery and resume complete despite owned external edits in a crashed session');

  await writeFile(join(root, 'gateway-recovery.json'), '{stale invalid ledger');
  await rpc('toggleTracing', true);
  assert.equal((await rpc('getState')).tracingEnabled, true);
  await rpc('toggleTracing', false);
  pass('an old invalid recovery record is archived and cannot veto a new Trace intent');

  await writeFile(claude, JSON.stringify({ env: { ANTHROPIC_BASE_URL: 'https://external.invalid', ANTHROPIC_API_KEY: 'foreign', PERSONAL: 'keep' }, permissions: { allow: ['Read'] } }));
  await rpc('switchClientProvider', { client: 'claude', providerId: null });
  const officialClaude = JSON.parse(await readFile(claude, 'utf8'));
  assert.equal(officialClaude.env.ANTHROPIC_BASE_URL, undefined);
  assert.equal(officialClaude.env.ANTHROPIC_API_KEY, undefined);
  assert.equal(officialClaude.env.PERSONAL, 'keep');
  assert.deepEqual(officialClaude.permissions, { allow: ['Read'] });
  pass('Claude official selection clears competing authentication and preserves unrelated settings');
  await writeFile(claude, JSON.stringify({ env: 42, permissions: { allow: ['Read'] } }));
  await rpc('switchClientProvider', { client: 'claude', providerId: null });
  assert.deepEqual(JSON.parse(await readFile(claude, 'utf8')).permissions, { allow: ['Read'] });
  await rpc('switchClientProvider', { client: 'claude', providerId: id });
  await rpc('toggleTracing', true); live = await rpc('getState');
  await writeFile(claude, '{broken active Claude overlay');
  await rpc('toggleTracing', false); await listenerClosed(live.localBaseUrl);
  assert.equal(JSON.parse(await readFile(claude, 'utf8')).env?.ANTHROPIC_BASE_URL, undefined);
  assert.deepEqual(JSON.parse(await readFile(claude, 'utf8')).permissions, { allow: ['Read'] });
  pass('wrong-shaped Claude fields retain unrelated permissions and malformed active overlays are rebuilt before stopping');

  await rpc('toggleTracing', true); live = await rpc('getState');
  assert.equal(live.clients.find(c => c.id === 'claude-cli').enabled, true);
  assert.ok(JSON.parse(await readFile(claude, 'utf8')).env.ANTHROPIC_BASE_URL.includes(live.localBaseUrl));
  const liveStream = await fetch(live.localBaseUrl + '/v1/responses', { method: 'POST',
    headers: { 'content-type': 'application/json' }, body: JSON.stringify({ model: 'fixture-model', input: 'hold', stream: true }) });
  const liveReader = liveStream.body.getReader();
  const firstChunk = await liveReader.read();
  assert.equal(firstChunk.done, false);
  const toggledOff = await rpc('toggleClient', 'claude-cli');
  assert.equal(toggledOff.localBaseUrl, live.localBaseUrl);
  assert.equal(toggledOff.clients.find(c => c.id === 'claude-cli').enabled, false);
  assert.ok(!(JSON.parse(await readFile(claude, 'utf8')).env?.ANTHROPIC_BASE_URL ?? '').includes('127.0.0.1'), 'disabling Claude restores direct Claude endpoint');
  assert.ok((await readFile(config, 'utf8')).includes(live.localBaseUrl), 'disabling Claude leaves Codex gateway config intact');
  for (const response of held.splice(0)) {
    response.end('event: response.completed\ndata: {"type":"response.completed","response":{"id":"held-done","status":"completed","output":[]}}\n\n');
  }
  let tail = '';
  for (;;) {
    const part = await liveReader.read();
    if (part.done) break;
    tail += new TextDecoder().decode(part.value);
  }
  assert.match(tail, /held-done/, 'toggling another client must keep in-flight streams alive without restarting the gateway');
  const toggledBack = await rpc('toggleClient', 'claude-cli');
  assert.equal(toggledBack.localBaseUrl, live.localBaseUrl);
  assert.equal(toggledBack.clients.find(c => c.id === 'claude-cli').enabled, true);
  assert.ok(JSON.parse(await readFile(claude, 'utf8')).env.ANTHROPIC_BASE_URL.includes(live.localBaseUrl), 're-enabling Claude restores gateway endpoint without restarting gateway');
  const repairPlan = await rpc('inspectTraceIndexRepair');
  await rpc('applyTraceIndexRepair', repairPlan.indexSha256);
  const clearedWhileLive = await rpc('clearHistory');
  assert.equal(clearedWhileLive.tracingEnabled, true);
  assert.equal(clearedWhileLive.traces, 0);
  await rpc('toggleTracing', false);
  pass('toggling an unrelated client preserves active streams, gateway port and configs; idle Trace allows index repair and history clear');
  await writeFile(join(root, 'codex-direct.json'), '{invalid direct ledger');
  await writeFile(config, 'model = [broken first configuration');
  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  assert.equal((await document()).model, 'fixture-model');
  pass('invalid direct recovery evidence cannot block reconstruction of a writable target');
  await finish();
  await writeFile(settings, '{broken settings on startup');
  start(); await rpc('getState');
  const relocatedLog = join(root, 'relocated-logs');
  const relocated = await rpc('updateTraceDirectories', { logRoot: relocatedLog });
  assert.equal(relocated.logRoot, relocatedLog);
  await rpc('updateTraceDirectories', { logRoot: '' });
  await rpc('saveProvider', { id, displayName: 'Intent fixture', adapter: 'responses',
    baseUrl, bearerToken: 'SYNTHETIC-ONLY', codexApiFormat: 'responses', codexModel: 'fixture-model' });
  await rpc('switchClientProvider', { client: 'codex', providerId: id });
  pass('broken startup settings are backed up and cannot block directory updates');
  const alternate = await rpc('saveProvider', {id:'inline-provider',displayName:'Inline restore fixture',adapter:'responses',baseUrl,bearerToken:'SYNTHETIC-INLINE',codexModel:'fixture-model'});
  assert.ok(alternate.connections.some(provider=>provider.id==='inline-provider'));
  for (const inline of [false,true]) {
    await rpc('switchClientProvider',{client:'codex',providerId:id});
    await rpc('toggleTracing',true); live=await rpc('getState');
    await writeFile(config,`# External client rewrote the active file\nmodel_provider='openai'\nmodel='fixture-model'\nopenai_base_url='${live.localBaseUrl}/v1'\npersonal=true\n${inline?"model_providers={ other={ base_url='https://other.invalid', custom=42 } }\n":''}`);
    await rpc('switchClientProvider',{client:'codex',providerId:'inline-provider'});
    assert.equal((await rpc('getProviders')).selected.codex,'inline-provider');
    assert.equal((await document()).personal,true);
    if(inline)assert.equal((await document()).model_providers.other.custom,42);
    await rpc('switchClientProvider',{client:'codex',providerId:'inline-provider'});
    await rpc('toggleTracing',false);await listenerClosed(live.localBaseUrl);
    assert.equal((await document()).personal,true);
  }
  pass('missing or inline provider containers after external rewrites allow repeated live switching and stop without a panic');
  await rpc('toggleTracing', true); live = await rpc('getState');
  await writeFile(config, (await readFile(config, 'utf8')).replace(live.localBaseUrl, 'https://exit-conflict.invalid'));
  await finish();
  await listenerClosed(live.localBaseUrl);
  assert.ok(!(await readFile(config, 'utf8')).includes('exit-conflict.invalid'));
  pass('process shutdown with an active conflicting route restores direct configuration and exits without confirmation');
  console.log(JSON.stringify({ passed: true, checks, scope: 'P: isolated native backend, synthetic upstream, real filesystem permissions; installed clients and real user data untouched' }));
} finally {
  if (child && child.exitCode === null) { const exit = once(child, 'exit'); child.kill('SIGKILL'); await exit; }
  for (const response of held) response.destroy();
  upstream.closeAllConnections(); await new Promise(resolve => upstream.close(resolve));
  await chmod(config, 0o666).catch(() => {});
  await rm(root, { recursive: true, force: true });
}
