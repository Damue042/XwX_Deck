import { parse as intentToml } from 'smol-toml';
import { clearFreshCompatibleFixture, nativeTestBinary, stopUnexecutedToolFixtures } from './test-support.mjs';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { mkdtemp, realpath, readFile, writeFile, mkdir, stat, readdir } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createHash } from 'node:crypto';

const FEATURE_SALT = 'kiro-feature-config-key-salt-3e9b1d7a';
const CR_FEATURE_KEY = createHash('sha256').update(FEATURE_SALT + 'create_response_api').digest('hex');
const LONG_TOOL = 'mcp__plugin_very_long_enterprise_server_name_exceeding_sixty_four_chars__lookup';

// Pure JS IEEE CRC32 + AWS EventStream binary frame encoder for GAR testing.
const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let b = 0; b < 8; b++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
  CRC_TABLE[i] = c >>> 0;
}
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (~c) >>> 0;
}
function eventStreamFrame(eventType, payloadObj, messageType = 'event') {
  const hdrParts = [];
  for (const [k, v] of [[':message-type', messageType], [':event-type', eventType], [':content-type', 'application/json']]) {
    const kb = Buffer.from(k, 'utf8');
    const vb = Buffer.from(v, 'utf8');
    const h = Buffer.alloc(1 + kb.length + 1 + 2 + vb.length);
    h[0] = kb.length;
    kb.copy(h, 1);
    h[1 + kb.length] = 7; // string
    h.writeUInt16BE(vb.length, 2 + kb.length);
    vb.copy(h, 4 + kb.length);
    hdrParts.push(h);
  }
  const headers = Buffer.concat(hdrParts);
  const payload = Buffer.from(JSON.stringify(payloadObj), 'utf8');
  const totalLen = 12 + headers.length + payload.length + 4;
  const frame = Buffer.alloc(totalLen);
  frame.writeUInt32BE(totalLen, 0);
  frame.writeUInt32BE(headers.length, 4);
  frame.writeUInt32BE(crc32(frame.subarray(0, 8)), 8);
  headers.copy(frame, 12);
  payload.copy(frame, 12 + headers.length);
  frame.writeUInt32BE(crc32(frame.subarray(0, totalLen - 4)), totalLen - 4);
  return frame;
}

const root = await mkdtemp(join(await realpath(tmpdir()), 'xwx-kiro-subscriptions-'));
let origin = '';
let serial = 0;
let nextEmail = 'enterprise@example.test';
let failOnce403 = false;
let exhaustUsEast1 = false;
const clients = new Map();
const authCodes = new Map();
const tokens = new Map();
const runtimeCalls = [];
let refreshCount = 0;

const server = createServer(async (req, res) => {
  const url = new URL(req.url, origin);
  let raw = '';
  for await (const chunk of req) raw += chunk;
  const body = raw ? (() => { try { return JSON.parse(raw); } catch { return {}; } })() : {};

  // OIDC dynamic client registration
  if (req.method === 'POST' && /^\/oidc\/[^/]+\/client\/register$/.test(url.pathname)) {
    assert.deepEqual(body.grantTypes, ['authorization_code', 'refresh_token']);
    assert.deepEqual(body.redirectUris, ['http://127.0.0.1/oauth/callback']);
    assert.ok(body.issuerUrl.startsWith('https://'));
    const id = `kiro-client-${++serial}`;
    const secret = `kiro-secret-${serial}`;
    clients.set(id, { secret, issuerUrl: body.issuerUrl });
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ clientId: id, clientSecret: secret, clientSecretExpiresAt: Math.floor(Date.now() / 1000) + 86400 }));
    return;
  }

  // OIDC authorize redirect (simulates user clicking Approve in browser)
  if (req.method === 'GET' && /^\/oidc\/[^/]+\/authorize$/.test(url.pathname)) {
    const clientId = url.searchParams.get('client_id');
    const redirectUri = url.searchParams.get('redirect_uri');
    const state = url.searchParams.get('state');
    const challenge = url.searchParams.get('code_challenge');
    assert.equal(url.searchParams.get('code_challenge_method'), 'S256');
    assert.ok(clients.has(clientId));
    const code = `aws-code-${++serial}`;
    authCodes.set(code, { kind: 'oidc', clientId, redirectUri, challenge, email: nextEmail });
    const target = new URL(redirectUri);
    target.searchParams.set('code', code);
    target.searchParams.set('state', state);
    res.statusCode = 302;
    res.setHeader('location', target.toString());
    res.end();
    return;
  }

  // OIDC token exchange & refresh
  if (req.method === 'POST' && /^\/oidc\/[^/]+\/token$/.test(url.pathname)) {
    const reg = clients.get(body.clientId);
    assert.ok(reg && reg.secret === body.clientSecret);
    res.setHeader('content-type', 'application/json');
    if (body.grantType === 'authorization_code') {
      const grant = authCodes.get(body.code);
      assert.ok(grant && grant.clientId === body.clientId && grant.redirectUri === body.redirectUri);
      assert.equal(createHash('sha256').update(body.codeVerifier).digest('base64url'), grant.challenge);
      const access = `kiro-access-${++serial}`;
      const refresh = `kiro-refresh-${serial}`;
      tokens.set(access, { email: grant.email, kind: 'enterprise', crArm: true, refresh });
      res.end(JSON.stringify({ accessToken: access, refreshToken: refresh, expiresIn: 3600 }));
      return;
    }
    if (body.grantType === 'refresh_token') {
      const prev = [...tokens.values()].find(v => v.refresh === body.refreshToken);
      if (!prev) { res.statusCode = 401; res.end(JSON.stringify({ error: 'invalid_grant' })); return; }
      refreshCount++;
      const access = `kiro-access-rotated-${++serial}`;
      const refresh = `kiro-refresh-rotated-${serial}`;
      tokens.set(access, { ...prev, refresh });
      res.end(JSON.stringify({ accessToken: access, refreshToken: refresh, expiresIn: 3600 }));
      return;
    }
  }

  // Kiro Portal signin (social Google flow -> legacy GAR arm)
  if (req.method === 'GET' && url.pathname === '/portal/signin') {
    const redirectUri = url.searchParams.get('redirect_uri');
    const state = url.searchParams.get('state');
    const challenge = url.searchParams.get('code_challenge');
    const code = `portal-code-${++serial}`;
    authCodes.set(code, { kind: 'google', challenge, email: nextEmail });
    const target = new URL(`${redirectUri}/signin/callback`);
    target.searchParams.set('login_option', 'google');
    target.searchParams.set('code', code);
    target.searchParams.set('state', state);
    res.statusCode = 302;
    res.setHeader('location', target.toString());
    res.end();
    return;
  }

  // Kiro Auth Service social token exchange
  if (req.method === 'POST' && url.pathname === '/auth/us-east-1/oauth/token') {
    const grant = authCodes.get(body.code);
    assert.ok(grant && grant.kind === 'google');
    assert.equal(createHash('sha256').update(body.code_verifier).digest('base64url'), grant.challenge);
    const access = `kiro-access-social-${++serial}`;
    const refresh = `kiro-refresh-social-${serial}`;
    const arn = 'arn:aws:codewhisperer:us-east-1:123456789012:profile/SOCIAL001';
    tokens.set(access, { email: grant.email, kind: 'social', crArm: false, refresh, arn });
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({ accessToken: access, refreshToken: refresh, expiresIn: 3600, profileArn: arn }));
    return;
  }

  const bearer = (req.headers.authorization || '').replace(/^Bearer /, '');
  const session = tokens.get(bearer);

  // Management API: List-Available-Profiles (dual-region for Enterprise)
  const mgmtProfile = url.pathname.match(/^\/management\/([^/]+)\/List-Available-Profiles$/);
  if (req.method === 'POST' && mgmtProfile) {
    if (!session) { res.statusCode = 403; res.end('{"message":"invalid token"}'); return; }
    const region = mgmtProfile[1];
    res.setHeader('content-type', 'application/json');
    if (session.kind === 'enterprise') {
      const suffix = region === 'us-east-1' ? 'ENTUS001' : 'ENTEU001';
      res.end(JSON.stringify({ profiles: [{ arn: `arn:aws:codewhisperer:${region}:123456789012:profile/${suffix}` }] }));
    } else {
      res.end(JSON.stringify({ profiles: region === 'us-east-1' ? [{ arn: session.arn }] : [] }));
    }
    return;
  }

  // Management API: Get-Usage-Limits
  const mgmtUsage = url.pathname.match(/^\/management\/([^/]+)\/Get-Usage-Limits$/);
  if (req.method === 'GET' && mgmtUsage) {
    if (!session) { res.statusCode = 403; res.end('{"message":"invalid token"}'); return; }
    const region = mgmtUsage[1];
    res.setHeader('content-type', 'application/json');
    const used = region === 'us-east-1' ? 200 : 600;
    res.end(JSON.stringify({
      userInfo: { email: session.email },
      subscriptionInfo: { subscriptionTitle: session.kind === 'enterprise' ? 'KIRO ENTERPRISE' : 'KIRO PRO' },
      overageConfiguration: { overageStatus: 'DISABLED' },
      nextDateReset: Math.floor(Date.now() / 1000) + 86400 * 15,
      usageBreakdownList: [{
        displayNamePlural: 'Credits',
        currentUsageWithPrecision: used,
        usageLimitWithPrecision: 1000
      }]
    }));
    return;
  }

  // Management API: List-Available-Models
  const mgmtModels = url.pathname.match(/^\/management\/([^/]+)\/List-Available-Models$/);
  if (req.method === 'GET' && mgmtModels) {
    if (!session) { res.statusCode = 403; res.end('{"message":"invalid token"}'); return; }
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({
      defaultModel: { modelId: 'claude-sonnet-4.6' },
      models: [
        {
          modelId: 'auto', modelName: 'Auto',
          tokenLimits: { maxInputTokens: 200000, maxOutputTokens: 32000 },
          supportedInputTypes: ['TEXT', 'IMAGE'], rateMultiplier: 1, rateUnit: 'Credit'
        },
        {
          modelId: 'claude-sonnet-4.6', modelName: 'Claude Sonnet 4.6',
          tokenLimits: { maxInputTokens: 200000, maxOutputTokens: 64000 },
          supportedInputTypes: ['TEXT', 'IMAGE'], rateMultiplier: 1.3, rateUnit: 'Credit',
          additionalModelRequestFieldsSchema: {
            properties: {
              thinking: { properties: { type: { enum: ['adaptive', 'disabled'] } } },
              output_config: { properties: { effort: { enum: ['low', 'medium', 'high'] } } }
            }
          }
        }
      ]
    }));
    return;
  }

  // Runtime API: featureConfiguration
  const featMatch = url.pathname.match(/^\/runtime\/([^/]+)\/featureConfiguration$/);
  if (req.method === 'GET' && featMatch) {
    if (!session) { res.statusCode = 403; res.end('{"message":"invalid token"}'); return; }
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify({
      configuration: session.crArm ? { [CR_FEATURE_KEY]: 'create_response' } : {}
    }));
    return;
  }

  // Runtime API: CreateResponse (/v1/responses SSE)
  const crMatch = url.pathname.match(/^\/runtime\/([^/]+)\/v1\/responses$/);
  if (req.method === 'POST' && crMatch) {
    const region = crMatch[1];
    assert.equal(req.headers.cookie, undefined);
    if (!session) { res.statusCode = 403; res.end('{"message":"invalid token"}'); return; }
    if (failOnce403) {
      failOnce403 = false;
      res.statusCode = 403;
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({ error: { message: 'token expired', code: 'unauthorized' } }));
      return;
    }
    if (exhaustUsEast1 && region === 'us-east-1') {
      res.statusCode = 429;
      res.setHeader('content-type', 'application/json');
      res.end(JSON.stringify({ error: { message: 'Monthly credits reached', code: 'kiro:monthly_request_count' } }));
      return;
    }
    runtimeCalls.push({ transport: 'cr', region, headers: req.headers, body });
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
    const offeredTool = body.tools?.[0]?.name;
    if (offeredTool) {
      assert.ok(offeredTool.length <= 64, `expected shortened tool name <=64 chars, got ${offeredTool.length}`);
      res.write(`event: response.output_item.added\ndata: ${JSON.stringify({ type: 'response.output_item.added', item: { type: 'function_call', call_id: 'call_kiro_1', name: offeredTool } })}\n\n`);
      res.write(`event: response.function_call_arguments.delta\ndata: ${JSON.stringify({ type: 'response.function_call_arguments.delta', delta: '{"q":"kiro"}' })}\n\n`);
      res.write(`event: response.function_call_arguments.done\ndata: ${JSON.stringify({ type: 'response.function_call_arguments.done' })}\n\n`);
      res.write(`event: response.completed\ndata: ${JSON.stringify({ type: 'response.completed', response: { usage: { input_tokens: 42, output_tokens: 11 } } })}\n\n`);
      res.end();
      return;
    }
    res.write(`event: response.reasoning_text.delta\ndata: ${JSON.stringify({ type: 'response.reasoning_text.delta', delta: 'checking ' })}\n\n`);
    res.write(`event: response.output_text.delta\ndata: ${JSON.stringify({ type: 'response.output_text.delta', delta: `kiro-cr-${region}` })}\n\n`);
    res.write(`event: response.completed\ndata: ${JSON.stringify({ type: 'response.completed', response: { usage: { input_tokens: 30, output_tokens: 9 } } })}\n\n`);
    res.end();
    return;
  }

  // Runtime API: Legacy generateAssistantResponse (AWS EventStream binary framing)
  const garMatch = url.pathname.match(/^\/runtime\/([^/]+)\/generateAssistantResponse$/);
  if (req.method === 'POST' && garMatch) {
    const region = garMatch[1];
    assert.equal(req.headers.cookie, undefined);
    if (!session) { res.statusCode = 403; res.end('{"message":"invalid token"}'); return; }
    runtimeCalls.push({ transport: 'gar', region, headers: req.headers, body });
    res.writeHead(200, { 'content-type': 'application/vnd.amazon.eventstream' });
    res.write(eventStreamFrame('assistantResponseEvent', { content: `kiro-gar-${region}` }));
    res.write(eventStreamFrame('meteringEvent', { usage: 0.012 }));
    res.end();
    return;
  }

  res.statusCode = 404;
  res.end('{}');
});

server.listen(0, '127.0.0.1');
await once(server, 'listening');
origin = `http://127.0.0.1:${server.address().port}`;

let child;
const queue = [];
const start = () => {
  child = spawn(nativeTestBinary, ['--rpc', '--pilot-root', root, '--subscription-test-endpoint', origin], { stdio: ['pipe', 'pipe', 'inherit'] });
  createInterface({ input: child.stdout }).on('line', line => queue.shift()?.(JSON.parse(line)));
};
const call = (method, ...args) => new Promise((resolve, reject) => {
  const timer = setTimeout(() => reject(Error('timeout ' + method)), 35000);
  queue.push(v => { clearTimeout(timer); resolve(v); });
  child.stdin.write(JSON.stringify({ method, args }) + '\n');
});
const rpc = async (method, ...args) => {
  const r = await call(method, ...args);
  assert.equal(r.ok, true, r.error);
  return r.result;
};
const delay = ms => new Promise(r => setTimeout(r, ms));
async function completeLogin(input) {
  await rpc('beginSubscriptionSignIn', { platform: 'kiro', ...input });
  const authUrl = await rpc('subscriptionTestAuthorizationUrl');
  const parsed = new URL(authUrl);
  assert.ok(parsed.searchParams.has('code_challenge'));
  assert.ok(!parsed.searchParams.has('code_verifier'));
  // Follow the 302 redirect from mock OIDC/Portal to Deck's local callback server.
  const first = await fetch(authUrl, { redirect: 'manual' });
  assert.equal(first.status, 302);
  const cbUrl = first.headers.get('location');
  assert.ok(cbUrl && (cbUrl.startsWith('http://127.0.0.1:') || cbUrl.startsWith('http://localhost:')));
  await fetch(cbUrl);
  for (let i = 0; i < 100; i++) {
    const snap = await rpc('getSubscriptionAccounts');
    if (snap.flow && !['waiting', 'exchanging'].includes(snap.flow.status)) return snap;
    await delay(50);
  }
  throw Error('Kiro login timeout');
}
const pass = s => console.log('PASS ' + s);

start();
try {
  await clearFreshCompatibleFixture(rpc);

  // Reject invalid enterprise startUrl & invalid AWS region immediately.
  const badStart = await call('beginSubscriptionSignIn', { platform: 'kiro', loginMethod: 'enterprise', startUrl: 'http://insecure.example/start', region: 'us-east-1' });
  assert.equal(badStart.ok, false);
  const badRegion = await call('beginSubscriptionSignIn', { platform: 'kiro', loginMethod: 'enterprise', startUrl: 'https://d-fixture.awsapps.com/start', region: 'us-east-1.evil.com' });
  assert.equal(badRegion.ok, false);

  // 1. Enterprise IAM Identity Center PKCE login (CreateResponse experiment arm).
  const first = await completeLogin({ loginMethod: 'enterprise', startUrl: 'https://d-fixture.awsapps.com/start', region: 'us-east-1' });
  assert.equal(first.flow.status, 'complete', first.flow.error);
  const a = first.accounts.find(x => x.id === first.flow.accountId);
  assert.equal(a.platform, 'kiro');
  assert.equal(a.email, 'enterprise@example.test');
  assert.equal(a.loginProvider, 'Enterprise');
  assert.equal(a.plan, 'Kiro Enterprise');
  assert.equal(a.status, 'connected');

  // 2. Second account via Kiro Portal social Google login (legacy GAR EventStream arm).
  nextEmail = 'social@example.test';
  const second = await completeLogin({ loginMethod: 'portal' });
  assert.equal(second.flow.status, 'complete', second.flow.error);
  const b = second.accounts.find(x => x.id !== a.id);
  assert.equal(second.accounts.length, 2);
  assert.equal(b.loginProvider, 'Google');

  // Connect both accounts and inspect model catalog.
  const pa = (await rpc('connectSubscriptionAccount', a.id)).connections.find(c => c.subscriptionAccountId === a.id);
  const pb = (await rpc('connectSubscriptionAccount', b.id)).connections.find(c => c.subscriptionAccountId === b.id);
  assert.equal(pa.adapter, 'anthropic-messages');
  assert.equal(pa.codexApiFormat, 'anthropic-messages');
  const catalog = await rpc('fetchProviderModels', { providerId: pa.id });
  assert.deepEqual(catalog.map(m => m.id), ['claude-sonnet-4.6', 'auto']);
  assert.equal(catalog[0].providerCapabilities.contextWindow, 200000);
  assert.equal(catalog[0].providerCapabilities.maxOutputTokens, 64000);
  assert.equal(catalog[0].providerCapabilities.vision, true);
  assert.equal(catalog[0].providerCapabilities.reasoning, true);
  assert.deepEqual(catalog[0].providerCapabilities.levels, ['low', 'medium', 'high']);
  assert.equal(catalog[1].contextWindow, 200000);
  assert.equal(catalog[1].maxOutputTokens, 32000);
  assert.equal(catalog[1].vision, true);
  assert.deepEqual(catalog[1].inputModalities, ['text', 'image']);
  await rpc('switchClientProvider', { client: 'codex', providerId: pa.id });
  await rpc('updateCodexConfig', { expectedProviderId: pa.id, compatibleModel: 'claude-sonnet-4.6' });
  await rpc('switchClientProvider', { client: 'claude', providerId: pb.id });
  await rpc('updateClaudeModels', { sonnet: 'claude-sonnet-4.6' });
  const choices = (await rpc('getProviders')).selected;
  pass('Kiro Enterprise PKCE and Portal logins register isolated accounts and load model catalog');

  // 3. Wrong-account re-login rejected, rename & cancel preserve identity and selections.
  nextEmail = 'wrong@example.test';
  const wrong = await completeLogin({ accountId: a.id });
  assert.equal(wrong.flow.status, 'failed');
  assert.match(wrong.flow.error, /不一致/);
  await rpc('renameSubscriptionAccount', { accountId: a.id, label: 'Kiro 企业主号' });
  assert.deepEqual((await rpc('getProviders')).selected, choices);
  await rpc('beginSubscriptionSignIn', { platform: 'kiro', loginMethod: 'builderid', region: 'us-east-1' });
  assert.equal((await rpc('cancelSubscriptionSignIn')).flow.status, 'cancelled');
  await delay(100);
  assert.equal((await rpc('getSubscriptionAccounts')).accounts.length, 2);
  pass('wrong-account re-login, invalid inputs, rename and cancellation preserve identity and choices');

  // 4. Quota refresh reads dual-region credit balance.
  const usageSnap = await rpc('refreshSubscriptionUsage', { platform: 'kiro' });
  const aUsage = usageSnap.accounts.find(x => x.id === a.id);
  assert.equal(aUsage.quota.remainingPercent, 60);
  assert.ok(aUsage.quota.resetsAt > Math.floor(Date.now() / 1000));
  assert.equal(aUsage.quotaDetails.windows.length, 2);
  pass('Kiro dual-region credit usage refresh parses remaining percent and reset windows');

  // 5. Gateway inference: CreateResponse (Codex + long tool + 403 refresh + EU failover) & GAR EventStream (Claude).
  await mkdir(join(root, 'codex'), { recursive: true });
  await mkdir(join(root, 'claude'), { recursive: true });
  await writeFile(join(root, 'codex/config.toml'), 'model = "original"\n');
  await writeFile(join(root, 'claude/settings.json'), '{"env":{"ORIGINAL":"preserve"}}');
  await rpc('setSubscriptionRouting', { platform: 'kiro', policy: { strategy: 'fixed', fixedAccountId: a.id, excludedAccountIds: [], accountOrder: [a.id, b.id] } });
  const running = await rpc('toggleTracing', true);
  {
    const officialCodex = intentToml(await readFile(join(root, 'codex/config.toml'), 'utf8'));
    assert.equal(officialCodex.web_search, 'disabled', 'Kiro Codex overlay must disable unsupported upstream web_search');
    assert.ok(officialCodex.model_catalog_json, 'preserveOfficialLogin=true must publish Kiro model_catalog_json');
    const officialCatalog = JSON.parse(await readFile(officialCodex.model_catalog_json, 'utf8'));
    assert.deepEqual(officialCatalog.models.map(m => m.slug), ['claude-sonnet-4.6', 'auto']);
    assert.equal(officialCatalog.models[0].description, 'Anthropic');
    assert.equal(officialCatalog.models[0].visibility, 'list');

    await rpc('updateCodexEnhancements', { preserveOfficialLogin: false });
    const activeCodex = intentToml(await readFile(join(root, 'codex/config.toml'), 'utf8'));
    assert.equal(activeCodex.web_search, 'disabled');
    assert.equal(activeCodex.model_provider, 'xwx_deck');
    assert.equal(activeCodex.model_providers?.xwx_deck?.requires_openai_auth, false, 'Kiro Codex overlay with preserveOfficialLogin=false must skip official ChatGPT login');
    assert.equal(activeCodex.model_providers?.xwx_deck?.experimental_bearer_token, 'xwx-local-subscription');
    assert.ok(activeCodex.model_catalog_json, 'preserveOfficialLogin=false must publish Kiro model_catalog_json');
    const codexCatalog = JSON.parse(await readFile(activeCodex.model_catalog_json, 'utf8'));
    assert.deepEqual(codexCatalog.models.map(m => m.slug), ['claude-sonnet-4.6', 'auto']);
  }
  const modelsRes = await fetch(running.localBaseUrl + '/v1/models');
  assert.equal(modelsRes.status, 200);
  assert.deepEqual((await modelsRes.json()).data.map(m => m.id), ['claude-sonnet-4.6', 'auto']);

  const send = (path, body) => fetch(running.localBaseUrl + path, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: 'Bearer never-forward', cookie: 'never-forward' },
    body: JSON.stringify(body)
  });

  // Codex non-streaming (including Codex default cached web_search) -> CreateResponse SSE translated to Responses JSON.
  const r1 = await send('/v1/responses', {
    model: 'claude-sonnet-4.6',
    input: 'hello',
    tools: [{ type: 'web_search', external_web_access: false }],
    stream: false
  });
  assert.equal(r1.status, 200, await r1.clone().text());
  const r1Json = await r1.json();
  const r1Text = r1Json.output.filter(i => i.type === 'message').flatMap(i => i.content).map(c => c.text).join('');
  assert.equal(r1Text, 'kiro-cr-us-east-1');
  assert.equal(runtimeCalls.at(-1).headers['tokentype'], 'SSO_OIDC');
  assert.match(runtimeCalls.at(-1).headers['x-amzn-kiro-profile'], /ENTUS001$/);

  // Codex streaming SSE -> CreateResponse live translation.
  const rSse = await send('/v1/responses', { model: 'claude-sonnet-4.6', input: 'stream me', stream: true });
  assert.equal(rSse.status, 200);
  const sseText = await rSse.text();
  assert.match(sseText, /kiro-cr-us-east-1/);
  assert.match(sseText, /response\.completed/);

  // Long tool name (>64 chars) shortening & restoration + 403 token refresh rotation.
  failOnce403 = true;
  const rTool = await send('/v1/responses', {
    model: 'claude-sonnet-4.6',
    input: 'use tool',
    tools: [{ type: 'function', name: LONG_TOOL, parameters: { type: 'object', properties: { q: { type: 'string' } } } }],
    stream: false
  });
  assert.equal(rTool.status, 200, await rTool.clone().text());
  const rToolJson = await rTool.json();
  const toolCall = rToolJson.output.find(i => i.type === 'function_call');
  assert.equal(toolCall.name, LONG_TOOL);
  assert.deepEqual(JSON.parse(toolCall.arguments), { q: 'kiro' });
  assert.equal(refreshCount, 1);
  const storedRaw = await readFile(join(root, 'kiro-accounts.json'), 'utf8');
  assert.match(storedRaw, /kiro-refresh-rotated-/);

  // Dual-region credit failover: us-east-1 MONTHLY_REQUEST_COUNT -> eu-central-1 succeeds!
  exhaustUsEast1 = true;
  const rFailover = await send('/v1/responses', { model: 'claude-sonnet-4.6', input: 'failover', stream: false });
  assert.equal(rFailover.status, 200, await rFailover.clone().text());
  const rFailoverJson = await rFailover.json();
  const rFailoverText = rFailoverJson.output.filter(i => i.type === 'message').flatMap(i => i.content).map(c => c.text).join('');
  assert.equal(rFailoverText, 'kiro-cr-eu-central-1');
  assert.match(runtimeCalls.at(-1).headers['x-amzn-kiro-profile'], /ENTEU001$/);
  exhaustUsEast1 = false;

  // Legacy generateAssistantResponse (AWS EventStream binary) via account b (Claude /v1/messages).
  await rpc('setSubscriptionRouting', { platform: 'kiro', policy: { strategy: 'fixed', fixedAccountId: b.id, excludedAccountIds: [], accountOrder: [b.id, a.id] } });
  const rGar = await send('/v1/messages', { model: 'sonnet', max_tokens: 64, messages: [{ role: 'user', content: 'hi gar' }] });
  assert.equal(rGar.status, 200, await rGar.clone().text());
  const rGarJson = await rGar.json();
  assert.equal(rGarJson.content[0].text, 'kiro-gar-us-east-1');
  pass('CreateResponse SSE, AWS EventStream binary framing, >64-char tools, 403 refresh rotation and dual-region failover succeed');

  // 6. Stop Trace, verify direct file restoration, Trace transport metadata, and zero token leakage.
  await stopUnexecutedToolFixtures(rpc, 1);
  {
    const direct = intentToml(await readFile(join(root, 'codex/config.toml'), 'utf8'));
    assert.equal(direct.model_provider, 'openai');
    assert.notEqual(direct.model, 'claude-sonnet-4.6', 'direct official route must not keep a Gateway-only Kiro model');
    assert.equal(direct.web_search, undefined, 'restored direct codex config must not retain overlay web_search');
    assert.equal(direct.model_catalog_json, undefined, 'restored direct codex config must not retain overlay model_catalog_json');
  }
  assert.deepEqual(JSON.parse(await readFile(join(root, 'claude/settings.json'), 'utf8')), { env: { ORIGINAL: 'preserve' } });
  await assert.rejects(fetch(running.localBaseUrl + '/v1/models'));

  const records = (await Promise.all((await readdir(join(root, 'traces'))).filter(n => n.endsWith('.jsonl')).map(async n => (await readFile(join(root, 'traces', n), 'utf8')).trim().split('\n').map(JSON.parse)))).flat();
  const crRecords = records.filter(r => r.upstream.transport === 'kiro-create-response');
  const garRecords = records.filter(r => r.upstream.transport === 'kiro-event-stream');
  assert.equal(crRecords.length, 4);
  assert.equal(garRecords.length, 1);
  if (process.platform !== 'win32') assert.equal((await stat(join(root, 'kiro-accounts.json'))).mode & 0o777, 0o600);

  const exposed = JSON.stringify([await rpc('getProviders'), await rpc('getSubscriptionAccounts')]);
  assert.ok(!/kiro-access-|kiro-refresh-|kiro-secret-/.test(exposed), 'secrets must never enter renderer snapshots');

  await rpc('signOutSubscriptionAccount', a.id);
  const afterSignOut = await rpc('getSubscriptionAccounts');
  assert.equal(afterSignOut.accounts.find(v => v.id === a.id).status, 'signed-out');
  assert.equal(afterSignOut.accounts.find(v => v.id === b.id).status, 'connected');
  assert.deepEqual((await rpc('getProviders')).selected, choices);
  pass('Trace records both Kiro transports, credentials stay private, sign-out isolates accounts and direct files restore cleanly');

  const done = once(child, 'exit');
  child.stdin.end();
  assert.equal((await done)[0], 0);
  console.log(JSON.stringify({ passed: true, runtimeCalls: runtimeCalls.length, refreshCount, root }));
} finally {
  child?.kill('SIGTERM');
  server.closeAllConnections();
  server.close();
}
