import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { chmod, mkdir, mkdtemp, readFile, readdir, realpath, stat, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { createHash } from 'node:crypto';
import { startNativeRpc } from './rpc-test-session.mjs';
import * as testSupport from './test-support.mjs';
const { nativeTestBinary } = testSupport;

// This is a P-level, production-route fixture. All providers, keys and HTTP
// destinations belong to this temporary test. It does not run a real AI client.
const root = await mkdtemp(join(await realpath(tmpdir()), 'xwx-gemini-outbound-'));
const installationHome = join(root, 'installation-home');
const vscodeInstallation = join(installationHome, process.platform === 'darwin' ? 'Applications/Visual Studio Code.app/Contents' : 'Applications/Microsoft VS Code');
const calls = [], checks = [], caseFailures = [], sockets = new Set();
const observeProductionTimeout = process.env.XWX_GEMINI_TEST_PRODUCTION_TIMEOUT === '1';
const key = 'SYNTHETIC-GEMINI-UPSTREAM-KEY';
const signature = 'SYNTHETIC-PRIVATE-GEMINI-SIGNATURE-DO-NOT-LEAK';
const image = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j6xQAAAAASUVORK5CYII=';
const text = '你好，Gemini fixture';
const toolModel = 'gemini-3.1-pro-preview';
const anonymousToolModel = 'gemini-3-flash-preview';
const unsignedToolModel = 'gemini-2.5-flash';
const modelNames = ['gemini-basic', 'gemini-stream', toolModel, anonymousToolModel, unsignedToolModel, 'gemini-custom', 'gemini-claude', 'gemini-max', 'gemini-safety', 'gemini-eof', 'gemini-http-error', 'gemini-stream-error', 'gemini-cancel', 'gemini-timeout', 'gemini-bad-json'];
const deadline = (promise, ms = 12000) => {
  let timer;
  return Promise.race([promise, new Promise((_, reject) => { timer = setTimeout(() => reject(Error('Fixture deadline exceeded')), ms); })]).finally(() => clearTimeout(timer));
};
let releaseStream = () => {}, cancelledAtUpstream = false;
const partsOf = body => (body.contents ?? []).flatMap(content => content.parts ?? []);
const reply = (parts = [{ text }], finishReason = 'STOP') => ({
  responseId: 'gemini-response-fixture', modelVersion: 'gemini-fixture',
  candidates: [{ index: 0, content: { role: 'model', parts }, finishReason }],
  usageMetadata: { promptTokenCount: 11, candidatesTokenCount: 7, totalTokenCount: 18, cachedContentTokenCount: 3 },
});
function send(res, value, status = 200) { res.writeHead(status, { 'content-type': 'application/json' }); res.end(JSON.stringify(value)); }
function sse(value) { return `data: ${JSON.stringify(value)}\n\n`; }
const upstream = createServer(async (req, res) => {
  try {
    if (req.url === '/proxy/v1beta/models') {
      send(res, { models: modelNames.map(name => ({ name: `models/${name}`, supportedGenerationMethods: ['generateContent', 'streamGenerateContent'] })) });
      return;
    }
    let raw = ''; for await (const chunk of req) raw += chunk;
    const body = JSON.parse(raw);
    const url = new URL(req.url, 'http://fixture.invalid');
    const match = url.pathname.match(/^\/proxy\/v1beta\/models\/([^/]+):(generateContent|streamGenerateContent)$/);
    assert.ok(match, `Unexpected Gemini URL ${url.pathname}`);
    const model = decodeURIComponent(match[1]), streaming = match[2] === 'streamGenerateContent';
    const call = { path: req.url, model, body, headers: req.headers }; calls.push(call);
    assert.equal(req.headers['x-goog-api-key'], key);
    for (const name of ['authorization', 'cookie', 'proxy-authorization', 'openai-organization', 'openai-project', 'chatgpt-account-id']) assert.equal(req.headers[name], undefined, `incoming ${name} leaked`);
    for (const field of ['model', 'input', 'stream', 'include', 'previous_response_id', 'instructions', 'client_metadata']) assert.equal(body[field], undefined, `Responses field ${field} leaked`);
    assert.equal(url.search, streaming ? '?alt=sse' : '');
    if (model === 'gemini-http-error') { send(res, { error: { code: 400, message: `Invalid tools[0] schema token=${key}`, details: [{ thoughtSignature: signature }] } }, 400); return; }
    if (model === 'gemini-safety') { send(res, { promptFeedback: { blockReason: 'SAFETY' } }); return; }
    if (model === 'gemini-max') { send(res, reply([{ text: 'unfinished' }], 'MAX_TOKENS')); return; }
    if (model === toolModel || model === anonymousToolModel || (model === unsignedToolModel && body.tools?.length) || model === 'gemini-custom') {
      const returned = partsOf(body).filter(part => part.functionResponse);
      if (returned.length) { send(res, reply([{ text: 'tool results accepted' }])); return; }
      const declaration = body.tools?.flatMap(tool => tool.functionDeclarations ?? [])[0];
      assert.ok(declaration?.name, 'function declaration missing');
      if (partsOf(body).some(part => part.text === 'vscode isolation same')) {
        send(res, reply([{ functionCall: { id: 'same-native-id', name: declaration.name, args: { which: 'same' } }, thoughtSignature: `${signature}:${calls.length}` }]));
        return;
      }
      if (model === anonymousToolModel) {
        assert.equal(streaming, true);
        res.writeHead(200, { 'content-type': 'text/event-stream' });
        res.write(sse({ candidates: [{ index: 0, content: { role: 'model', parts: [{ functionCall: { name: declaration.name, args: { which: 'anonymous' } }, thoughtSignature: signature }] } }] }));
        await new Promise(resolve => { releaseStream = resolve; });
        if (!res.destroyed) res.end(sse({ candidates: [{ index: 0, finishReason: 'STOP' }], usageMetadata: { promptTokenCount: 11, candidatesTokenCount: 7, totalTokenCount: 18 } }));
        return;
      }
      if (model === unsignedToolModel) {
        send(res, reply([{ functionCall: { id: 'unsigned-one', name: declaration.name, args: { which: 'unsigned' } } }]));
        return;
      }
      send(res, reply(model === 'gemini-custom'
        ? [{ functionCall: { id: 'native-custom', name: declaration.name, args: { input: '*** Begin Patch\n*** End Patch' } }, thoughtSignature: signature }]
        : [
            { functionCall: { id: 'native-one', name: declaration.name, args: { which: 'first' } }, thoughtSignature: signature },
            { functionCall: { id: 'native-two', name: declaration.name, args: { which: 'second' } } },
          ]));
      return;
    }
    if (streaming) {
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      if (model === 'gemini-stream') {
        const counts = { usageMetadata: { promptTokenCount: 11, cachedContentTokenCount: 3, toolUsePromptTokenCount: 2 } };
        res.write(sse(counts)); res.write(sse(counts));
      }
      const first = Buffer.from(sse({ candidates: [{ index: 0, content: { role: 'model', parts: [{ text: '你好，' }] } }] }));
      // Split inside a multibyte sequence. Completion is gated on observation
      // of an actual downstream text delta, not wall-clock scheduling.
      const split = first.indexOf(Buffer.from('你')) + 1;
      res.write(first.subarray(0, split)); res.write(first.subarray(split, split + 1)); res.write(first.subarray(split + 1));
      if (model === 'gemini-eof') { res.end(); return; }
      if (model === 'gemini-stream-error') { res.end(sse({ error: { code: 503, message: 'fixture stream rejection' } })); return; }
      if (model === 'gemini-bad-json') { res.end('data: {invalid-json}\n\n' + sse(reply([{ text: 'must not complete after malformed data' }]))); return; }
      if (model === 'gemini-cancel') { res.on('close', () => { cancelledAtUpstream = true; }); return; }
      if (model === 'gemini-timeout') return;
      await new Promise(resolve => { releaseStream = resolve; });
      if (!res.destroyed) {
        if (model === 'gemini-stream') {
          const terminal = reply([{ text: 'Gemini fixture' }]);
          terminal.usageMetadata = { candidatesTokenCount: 7, thoughtsTokenCount: 2, totalTokenCount: 22 };
          res.write(sse(terminal));
          res.end(sse({ usageMetadata: { toolUsePromptTokenCount: 2, candidatesTokenCount: 7, thoughtsTokenCount: 2, totalTokenCount: 22 } }));
        } else res.end(sse(reply([{ text: 'Gemini fixture' }])));
      }
      return;
    }
    send(res, reply());
  } catch (error) {
    if (!res.headersSent) send(res, { error: { message: String(error.message) } }, 500);
    else res.destroy(error);
  }
});
upstream.on('connection', socket => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
upstream.listen(0, '127.0.0.1'); await once(upstream, 'listening');
const base = `http://127.0.0.1:${upstream.address().port}/proxy/v1beta`;
const app = startNativeRpc(root, [], 25000, { XWX_CLIENT_INSTALLATIONS_TEST_HOME: installationHome });
let state, passed = false, failure, productionTimeoutObserved = false;
const pass = name => { checks.push(name); console.log(`PASS ${name}`); };
const headers = session => ({ 'content-type': 'application/json', authorization: 'Bearer SYNTHETIC-INCOMING-TOKEN', cookie: 'SYNTHETIC-INCOMING-COOKIE', 'x-goog-api-key': 'SYNTHETIC-INCOMING-GOOGLE-KEY', 'chatgpt-account-id': 'SYNTHETIC-INCOMING-ACCOUNT', 'openai-project': 'SYNTHETIC-INCOMING-PROJECT', 'openai-organization': 'SYNTHETIC-INCOMING-ORG', ...(session ? { 'x-session-id': session } : {}) });
async function post(body, { client = 'codex', session = 'fixture-session', signal } = {}) {
  return fetch(state.localBaseUrl + (client === 'claude' ? '/v1/messages' : '/v1/responses'), {
    method: 'POST', headers: headers(session), body: JSON.stringify(body), signal,
  });
}
async function json(body, options) {
  const response = await post(body, options), raw = await response.text();
  assert.equal(response.status, 200, raw); assert.doesNotMatch(raw, /PRIVATE-GEMINI-SIGNATURE|SYNTHETIC-INCOMING|UPSTREAM-KEY/);
  return JSON.parse(raw);
}
async function stream(body, options, deltaPattern = /response\.output_text\.delta|content_block_delta/, readDeadlineMs = 12000) {
  const response = await post({ ...body, stream: true }, options);
  const reader = response.body.getReader(), decoder = new TextDecoder('utf-8', { fatal: true }); let raw = '', delta = false;
  try {
    while (true) {
      const result = await deadline(reader.read(), readDeadlineMs); if (result.done) { raw += decoder.decode(); break; }
      raw += decoder.decode(result.value, { stream: true });
      if (!delta && deltaPattern.test(raw)) { delta = true; releaseStream(); }
    }
  } finally { releaseStream(); }
  assert.doesNotMatch(raw, /PRIVATE-GEMINI-SIGNATURE|SYNTHETIC-INCOMING|UPSTREAM-KEY/);
  return { raw, status: response.status, delta };
}
function outputText(value) { return value.output?.flatMap(item => item.content ?? []).map(part => part.text ?? '').join('') ?? ''; }
try {
  // Each edition owns its existing fresh-registry fixture contract. Resolve
  // that one exported helper without embedding an edition default in this
  // common driver. The RPC uses only this newly created --pilot-root.
  const freshHelpers = Object.entries(testSupport).filter(([name, value]) => /^clearFresh.+Fixture$/.test(name) && typeof value === 'function');
  assert.equal(freshHelpers.length, 1, 'Expected one edition-owned fresh-registry helper');
  await freshHelpers[0][1](app.rpc);
  assert.deepEqual((await app.rpc('getProviders')).connections, []);
  await app.rpc('getState');
  const resources = join(vscodeInstallation, process.platform === 'darwin' ? 'Resources/app' : 'resources/app');
  await mkdir(resources, { recursive: true });
  const executable = join(vscodeInstallation, process.platform === 'darwin' ? 'MacOS/Electron' : 'Code.exe');
  if (process.platform === 'darwin') await mkdir(join(vscodeInstallation, 'MacOS'), { recursive: true });
  await writeFile(executable, 'installation fixture');
  if (process.platform === 'darwin') await chmod(executable, 0o700);
  await writeFile(join(resources, 'package.json'), '{"version":"1.141.2"}');
  await writeFile(join(resources, 'product.json'), '{"applicationName":"code","nameShort":"Code"}');
  const registry = await app.rpc('saveProvider', { displayName: 'Gemini outbound fixture', adapter: 'gemini', baseUrl: base, bearerToken: key, codexApiFormat: 'gemini', codexModel: 'gemini-basic' });
  const provider = registry.connections.find(p => p.displayName === 'Gemini outbound fixture'); assert.ok(provider);
  const catalog = await app.rpc('fetchProviderModels', { providerId: provider.id, refresh: true });
  assert.ok(catalog.find(model => model.id === 'gemini-basic')?.clients.includes('codex'));
  assert.ok(catalog.find(model => model.id === 'gemini-basic')?.clients.includes('claude'));
  await app.rpc('switchClientProvider', { client: 'codex', providerId: provider.id });
  await app.rpc('switchClientProvider', { client: 'claude', providerId: provider.id });
  await app.rpc('updateClaudeModels', { expectedProviderId: provider.id, sonnet: 'gemini-claude' });
  await app.rpc('addModelClient', 'vscode');
  await app.rpc('setClientRoute', { client: 'vscode', providerId: provider.id, model: toolModel });
  state = await app.rpc('toggleTracing', true);
  pass('Gemini native catalog and explicit adapter are accepted for both client routes');

  const beforeMissingIdentity = calls.length;
  const missingIdentity = await post({ model: 'gemini-basic', input: 'unscoped request' }, { session: null });
  assert.equal(missingIdentity.status, 400, await missingIdentity.text()); assert.equal(calls.length, beforeMissingIdentity);
  pass('Gemini requests without a stable client session identity are refused before reaching the upstream');

  let value = await json({ model: 'gemini-basic', instructions: 'SYSTEM fixture', input: [{ role: 'developer', content: 'DEVELOPER fixture' }, { role: 'user', content: [{ type: 'input_text', text: 'fixture user' }, { type: 'input_image', image_url: `data:image/png;base64,${image}` }] }], include: ['output.encrypted_content'], parallel_tool_calls: true, tool_choice: 'auto', text: { format: { type: 'text' } }, client_metadata: { thread_id: 'fixture-session' } });
  assert.equal(value.object, 'response'); assert.equal(value.status, 'completed'); assert.equal(outputText(value), text);
  assert.equal(value.usage.input_tokens, 11); assert.equal(value.usage.output_tokens, 7);
  const sent = calls.at(-1).body;
  assert.match(JSON.stringify(sent.systemInstruction), /SYSTEM fixture/); assert.match(JSON.stringify(sent.systemInstruction), /DEVELOPER fixture/);
  assert.ok(partsOf(sent).some(part => part.inlineData?.mimeType === 'image/png' && part.inlineData.data === image));
  pass('Responses JSON preserves system/developer, inline image, real usage and strips private include/client credentials');
  value = await json({ model: 'gemini-basic', input: 'native client metadata session', client_metadata: { thread_id: 'metadata-only-thread' } }, { session: null });
  assert.equal(value.status, 'completed'); assert.equal(calls.at(-1).body.client_metadata, undefined);
  pass('a native client_metadata thread identity can scope the request without leaking that object upstream');

  const streamed = await stream({ model: 'gemini-stream', input: 'stream fixture' });
  assert.equal(streamed.status, 200); assert.ok(streamed.delta, 'live delta was buffered until completion');
  assert.match(streamed.raw, /response\.completed/); assert.match(streamed.raw, /你好/); assert.match(streamed.raw, /Gemini fixture/);
  const streamedEvents = streamed.raw.split('\n').filter(line => line.startsWith('data: ')).map(line => JSON.parse(line.slice(6)));
  const streamFinal = streamedEvents.find(event => event.type === 'response.completed')?.response; assert.ok(streamFinal);
  assert.equal(streamFinal.usage.input_tokens, 13); assert.equal(streamFinal.usage.output_tokens, 9); assert.equal(streamFinal.usage.total_tokens, 22);
  assert.equal(streamFinal.usage.input_tokens_details.cached_tokens, 3); assert.equal(streamFinal.usage.output_tokens_details.reasoning_tokens, 2);
  pass('Gemini SSE has live UTF-8 deltas and merges sparse usage-only frames without accumulating duplicate snapshots');

  const tool = { type: 'function', name: 'lookup', parameters: { type: 'object', properties: { which: { type: 'string' } }, required: ['which'] } };
  const toolInput = { model: toolModel, input: 'call both', tools: [tool] };
  const first = await json(toolInput, { session: 'parallel-tools' });
  const functions = first.output.filter(item => item.type === 'function_call'); assert.equal(functions.length, 2);
  assert.equal(new Set(functions.map(item => item.call_id)).size, 2);
  assert.deepEqual(functions.map(item => JSON.parse(item.arguments).which), ['first', 'second']);
  value = await json({ ...toolInput, input: [{ role: 'user', content: 'call both' }, ...first.output, ...functions.map(item => ({ type: 'function_call_output', call_id: item.call_id, output: `result:${JSON.parse(item.arguments).which}` }))] }, { session: 'parallel-tools' });
  assert.equal(outputText(value), 'tool results accepted');
  const replay = calls.at(-1).body.contents.flatMap(content => content.parts ?? []);
  assert.ok(replay.some(part => part.thoughtSignature === signature), 'upstream signature was not restored');
  assert.equal(replay.filter(part => part.functionResponse).length, 2);
  pass('parallel same-name tools keep distinct IDs and restore the exact signed model turn for the second request');

  const customInput = { model: 'gemini-custom', input: 'custom fixture', tools: [{ type: 'custom', name: 'apply_patch', description: 'fixture only' }] };
  const custom = await json(customInput, { session: 'custom-tool' });
  const customCall = custom.output.find(item => item.type === 'custom_tool_call'); assert.ok(customCall); assert.match(customCall.id, /^ctc_/); assert.equal(customCall.name, 'apply_patch'); assert.match(customCall.input, /Begin Patch/);
  value = await json({ ...customInput, input: [{ role: 'user', content: 'custom fixture' }, ...custom.output, { type: 'custom_tool_call_output', call_id: customCall.call_id, output: 'fixture patch not executed' }] }, { session: 'custom-tool' });
  assert.equal(outputText(value), 'tool results accepted');
  pass('custom apply_patch is a reversible input-string function wrapper across a signed two-turn exchange');

  const anonymousInput = { model: anonymousToolModel, input: 'anonymous stream tool', tools: [tool] };
  const anonymousStream = await stream(anonymousInput, { session: 'anonymous-tools' }, /response\.function_call_arguments\.delta/);
  assert.equal(anonymousStream.status, 200); assert.ok(anonymousStream.delta);
  const anonymousEvents = anonymousStream.raw.split('\n').filter(line => line.startsWith('data: ')).map(line => JSON.parse(line.slice(6)));
  const anonymousFinal = anonymousEvents.find(event => event.type === 'response.completed')?.response;
  assert.ok(anonymousFinal, anonymousStream.raw);
  const anonymousCall = anonymousFinal.output.find(item => item.type === 'function_call'); assert.ok(anonymousCall?.call_id);
  const announcedCall = anonymousEvents.find(event => event.type === 'response.output_item.added' && event.item.type === 'function_call')?.item;
  assert.equal(anonymousCall.call_id, announcedCall.call_id, 'anonymous tool ID changed between the live delta and completed output');
  value = await json({ ...anonymousInput, input: [{ role: 'user', content: 'anonymous stream tool' }, ...anonymousFinal.output, { type: 'function_call_output', call_id: anonymousCall.call_id, output: 'anonymous tool result' }] }, { session: 'anonymous-tools' });
  assert.equal(outputText(value), 'tool results accepted');
  assert.ok(partsOf(calls.at(-1).body).some(part => part.thoughtSignature === signature));
  pass('a streamed tool without vendor response/call IDs retains one stable generated ID and signed continuation');

  const unsignedInput = { model: unsignedToolModel, input: 'unsigned 2.x tool', tools: [tool] };
  const unsigned = await json(unsignedInput, { session: 'unsigned-tools' });
  const unsignedCall = unsigned.output.find(item => item.type === 'function_call'); assert.ok(unsignedCall);
  value = await json({ ...unsignedInput, input: [{ role: 'user', content: 'unsigned 2.x tool' }, ...unsigned.output, { type: 'function_call_output', call_id: unsignedCall.call_id, output: 'unsigned result' }] }, { session: 'unsigned-tools' });
  assert.equal(outputText(value), 'tool results accepted');
  assert.equal(partsOf(calls.at(-1).body).some(part => Object.hasOwn(part, 'thoughtSignature')), false);
  pass('a valid unsigned Gemini 2.5 tool exchange works without manufacturing a signature');

  const beforeReplay = calls.length;
  const replayResponse = await post({ ...toolInput, input: [{ role: 'user', content: 'call both' }, ...first.output, ...functions.map(item => ({ type: 'function_call_output', call_id: item.call_id, output: 'foreign result' }))] }, { session: 'foreign-session' });
  const replayRaw = await replayResponse.text();
  assert.notEqual(replayResponse.status, 200, replayRaw); assert.equal(calls.length, beforeReplay, 'foreign signed context was forwarded');
  pass('a different session cannot replay another session signed model context');

  const beforeMutation = calls.length;
  const mutated = structuredClone(first.output);
  const changed = mutated.find(item => item.type === 'function_call'); changed.arguments = '{"which":"changed"}';
  const mutationResponse = await post({ ...toolInput, input: [{ role: 'user', content: 'call both' }, ...mutated, ...functions.map(item => ({ type: 'function_call_output', call_id: item.call_id, output: 'changed result' }))] }, { session: 'parallel-tools' });
  assert.notEqual(mutationResponse.status, 200, await mutationResponse.text()); assert.equal(calls.length, beforeMutation);
  pass('changed visible tool arguments cannot acquire the signature of the original model turn');

  const otherRegistry = await app.rpc('saveProvider', { displayName: 'Different Gemini owner fixture', adapter: 'gemini', baseUrl: base, bearerToken: `${key}-OTHER`, codexApiFormat: 'gemini', codexModel: toolModel });
  const otherProvider = otherRegistry.connections.find(p => p.displayName === 'Different Gemini owner fixture');
  await app.rpc('switchClientProvider', { client: 'codex', providerId: otherProvider.id }); state = await app.rpc('getState');
  const beforeOwnerReplay = calls.length;
  const ownerReplay = await post({ ...toolInput, input: [{ role: 'user', content: 'call both' }, ...first.output, ...functions.map(item => ({ type: 'function_call_output', call_id: item.call_id, output: 'other owner result' }))] }, { session: 'parallel-tools' });
  assert.notEqual(ownerReplay.status, 200, await ownerReplay.text()); assert.equal(calls.length, beforeOwnerReplay);
  await app.rpc('switchClientProvider', { client: 'codex', providerId: provider.id }); state = await app.rpc('getState');
  pass('another provider and credential identity cannot reuse the signed context even with the same session and model');

  const beforeClientReplay = calls.length;
  const otherClient = await post({ model: toolModel, max_tokens: 128, messages: [
    { role: 'user', content: 'call both' },
    { role: 'assistant', content: functions.map(item => ({ type: 'tool_use', id: item.call_id, name: item.name, input: JSON.parse(item.arguments) })) },
    { role: 'user', content: functions.map(item => ({ type: 'tool_result', tool_use_id: item.call_id, content: 'cross-client result' })) },
  ] }, { client: 'claude', session: 'parallel-tools' });
  assert.equal(otherClient.status, 400, await otherClient.text()); assert.equal(calls.length, beforeClientReplay);
  pass('Claude Messages cannot read the Responses signed turn with the same provider, model and session ID');

  value = await json({ ...toolInput, input: [{ role: 'user', content: 'call both' }, ...first.output,
    ...functions.map(item => ({ type: 'function_call_output', call_id: item.call_id, output: `grouped:${JSON.parse(item.arguments).which}` })),
    { role: 'user', content: 'new user after tools' },
  ] }, { session: 'parallel-tools' });
  assert.equal(outputText(value), 'tool results accepted');
  const groupedContents = calls.at(-1).body.contents;
  const resultsAt = groupedContents.findIndex(content => content.parts?.some(part => part.functionResponse));
  assert.ok(resultsAt >= 0);
  assert.ok(groupedContents[resultsAt].parts.every(part => part.functionResponse), 'tool results merged with ordinary user content');
  assert.ok(groupedContents[resultsAt + 1]?.parts.some(part => part.text === 'new user after tools'), 'ordinary user content after tools was not preserved separately');
  pass('function results remain a separate Gemini user Content before a following ordinary user message');

  const beforeToolImage = calls.length;
  const toolImageResult = await post({ ...unsignedInput, input: [{ role: 'user', content: 'unsigned 2.x tool' }, ...unsigned.output,
    { type: 'function_call_output', call_id: unsignedCall.call_id, output: [{ type: 'input_text', text: 'tool image' }, { type: 'input_image', image_url: `data:image/png;base64,${image}` }] },
  ] }, { session: 'unsigned-tools' });
  assert.equal(toolImageResult.status, 200, await toolImageResult.clone().text());
  const afterImage = await toolImageResult.json();
  assert.equal(afterImage.status, 'completed');
  assert.equal(calls.length, beforeToolImage + 1);
  const imageContents = calls.at(-1).body.contents;
  const resultIndex = imageContents.findIndex(content => content.parts.some(part => part.functionResponse));
  assert.ok(resultIndex >= 0);
  assert.match(JSON.stringify(imageContents[resultIndex]), /tool image/);
  assert.ok(!imageContents[resultIndex].parts.some(part => part.inlineData));
  assert.ok(imageContents.slice(resultIndex + 1).some(content => content.role === 'user'
    && content.parts.some(part => part.inlineData?.data === image)));
  pass('tool-result image arrays preserve the function response and carry the image in a following user turn');
  await json({ ...unsignedInput, input: [{ role: 'user', content: 'unsigned 2.x tool' }, ...unsigned.output,
    { type: 'function_call_output', call_id: unsignedCall.call_id, output: [{ type: 'input_text', text: 'tool image' }, { type: 'input_image', image_url: `data:image/png;base64,${image}` }] },
    ...afterImage.output, { role: 'user', content: 'continue after image' },
  ] }, { session: 'unsigned-tools' });
  const imageReplay = calls.at(-1).body.contents;
  const imageAt = imageReplay.findIndex(content => content.parts.some(part => part.inlineData?.data === image));
  const answerAt = imageReplay.findIndex(content => content.role === 'model' && content.parts.some(part => part.text === 'tool results accepted'));
  assert.ok(imageAt >= 0 && imageAt < answerAt, 'tool image moved after the later signed answer on replay');
  pass('continuing after an image preserves the original image, answer and new prompt order');

  value = await json({ model: 'gemini-2.5-flash', input: 'ordinary Codex options', include: ['output.encrypted_content'], reasoning: { effort: 'medium', summary: 'auto' }, parallel_tool_calls: true, tool_choice: 'auto', text: { format: { type: 'text' }, verbosity: 'medium' } }, { session: 'default-codex-options' });
  assert.equal(value.status, 'completed'); assert.equal(calls.at(-1).body.generationConfig.thinkingConfig.thinkingBudget, 8192);
  pass('ordinary supported Codex reasoning options map to the documented Gemini thinking budget without opaque include leakage');
  value = await json({ model: 'gemini-basic', input: 'serial no-tool request', parallel_tool_calls: false }); assert.equal(value.status, 'completed');
  const serialResponse = await post({ ...toolInput, parallel_tool_calls: false }, { session: 'serial-tools' });
  const serialRaw = await serialResponse.text(); assert.notEqual(serialResponse.status, 200, serialRaw); assert.doesNotMatch(serialRaw, /"status":"completed"/);
  assert.equal((await app.rpc('getState')).waitingTools, 0, 'rejected parallel tools were registered as executable outstanding work');
  pass('serial-tool requests are accepted but an upstream parallel result is rejected before tool execution');

  value = await json({ model: 'sonnet', system: 'Claude system', messages: [{ role: 'user', content: 'Claude fixture' }], max_tokens: 128 }, { client: 'claude', session: 'claude-json' });
  assert.equal(value.type, 'message'); assert.equal(value.content.find(part => part.type === 'text').text, text); assert.equal(value.stop_reason, 'end_turn');
  pass('Claude Messages JSON takes the Gemini native upstream and returns native Messages');
  const claudeStream = await stream({ model: 'gemini-stream', messages: [{ role: 'user', content: 'Claude stream fixture' }], max_tokens: 128 }, { client: 'claude', session: 'claude-stream' });
  assert.ok(claudeStream.delta); assert.match(claudeStream.raw, /event: message_start/); assert.match(claudeStream.raw, /event: message_stop/);
  pass('Claude Messages SSE has incremental content and a real native terminal event');

  const beforeUnscopedChat = calls.length;
  const unscopedChat = await fetch(state.localBaseUrl + '/v1/chat/completions', {
    method: 'POST', headers: headers(null), body: JSON.stringify({ model: 'gemini-basic', messages: [{ role: 'user', content: 'unscoped chat' }] }),
  });
  assert.equal(unscopedChat.status, 400, await unscopedChat.text()); assert.equal(calls.length, beforeUnscopedChat);
  const vscodeToolDef = { type: 'function', function: { name: 'lookup', parameters: { type: 'object', properties: { which: { type: 'string' } }, required: ['which'] } } };
  const vscodeTurn1Res = await fetch(state.localBaseUrl + '/clients/vscode/v1/chat/completions', {
    method: 'POST', headers: headers(null), body: JSON.stringify({ model: toolModel, messages: [{ role: 'user', content: 'vscode tool call' }], tools: [vscodeToolDef] }),
  });
  const vscodeTurn1Raw = await vscodeTurn1Res.text();
  assert.equal(vscodeToolDef.type, 'function'); assert.equal(vscodeTurn1Res.status, 200, vscodeTurn1Raw);
  const vscodeTurn1 = JSON.parse(vscodeTurn1Raw);
  const vscodeCalls = vscodeTurn1.choices[0].message.tool_calls; assert.equal(vscodeCalls.length, 2);
  const vscodeTurn2Res = await fetch(state.localBaseUrl + '/clients/vscode/v1/chat/completions', {
    method: 'POST', headers: headers(null), body: JSON.stringify({
      model: toolModel,
      tools: [vscodeToolDef],
      messages: [
        { role: 'user', content: 'vscode tool call' },
        { role: 'assistant', content: '', tool_calls: vscodeCalls },
        ...vscodeCalls.map(tc => ({ role: 'tool', tool_call_id: tc.id, content: `vscode:${JSON.parse(tc.function.arguments).which}` })),
      ],
    }),
  });
  const vscodeTurn2Raw = await vscodeTurn2Res.text();
  assert.equal(vscodeTurn2Res.status, 200, vscodeTurn2Raw);
  assert.equal(JSON.parse(vscodeTurn2Raw).choices[0].message.content, 'tool results accepted');
  assert.ok(partsOf(calls.at(-1).body).some(part => part.thoughtSignature === signature));
  pass('client-scoped Chat Completions route isolates and replays Gemini signed tool turns without requiring a native session header');

  const vscodePost = async messages => {
    const result = await fetch(state.localBaseUrl + '/clients/vscode/v1/chat/completions', { method: 'POST', headers: headers(null), body: JSON.stringify({ model: toolModel, tools: [vscodeToolDef], messages }) });
    const raw = await result.text(); assert.equal(result.status, 200, raw); return JSON.parse(raw).choices[0].message;
  };
  const firstMessages = [{ role: 'user', content: 'vscode isolation same' }];
  const beforeIsolation = calls.length;
  const isolated = await Promise.all([vscodePost(firstMessages), vscodePost(firstMessages)]);
  assert.notEqual(isolated[0].tool_calls[0].id, isolated[1].tool_calls[0].id, 'same upstream ID/name/arguments must get distinct Gateway IDs');
  const issuedSignatures = calls.slice(beforeIsolation).map((_, i) => `${signature}:${beforeIsolation + i + 1}`);
  const beforeContinuation = calls.length;
  await Promise.all(isolated.map((message, i) => vscodePost([...firstMessages, message, { role: 'tool', tool_call_id: message.tool_calls[0].id, content: `conversation-${i}` }])));
  const replayed = calls.slice(beforeContinuation).map(call => partsOf(call.body).find(part => part.thoughtSignature)?.thoughtSignature);
  assert.deepEqual([...replayed].sort(), [...issuedSignatures].sort());
  assert.equal(new Set(replayed).size, 2);
  pass('parallel VS Code conversations with identical text, upstream IDs, tool names and arguments replay only their own invocation signature');

  for (const [name, changes] of [
    ['explicit unsupported reasoning effort', { reasoning: { effort: 'fixture-unmapped-effort' } }],
    ['invalid native client metadata shape', { client_metadata: 'not-an-object' }],
    ['unknown private request field', { x_fixture_unimplemented_control: true }],
    ['remote file input', { input: [{ role: 'user', content: [{ type: 'input_file', file_id: 'fixture-remote-file' }] }] }],
    ['built-in web search', { tools: [{ type: 'web_search' }] }],
  ]) {
    const before = calls.length, response = await post({ model: 'gemini-basic', input: 'unsupported fixture', ...changes }, { session: `unsupported-${checks.length}` });
    const raw = await response.text(); assert.equal(response.status, 400, `${name}: ${raw}`); assert.equal(calls.length, before, `${name} was silently forwarded`);
    pass(`unsupported request is explicit and has no upstream side effect: ${name}`);
  }
  const maxResponse = await post({ model: 'gemini-max', input: 'truncated fixture' }, { session: 'gemini-max' });
  const maxRaw = await maxResponse.text();
  const maxValue = JSON.parse(maxRaw);
  if (maxResponse.status === 200) {
    assert.equal(maxValue.status, 'incomplete');
    assert.equal(maxValue.incomplete_details.reason, 'max_output_tokens');
  }
  assert.notEqual(maxValue.status, 'completed');
  pass('MAX_TOKENS preserves an incomplete result instead of claiming completion');
  for (const model of ['gemini-safety', 'gemini-http-error']) {
    const response = await post({ model, input: 'negative fixture' }, { session: model }), raw = await response.text();
    assert.notEqual(response.status, 200, `${model}: ${raw}`); assert.doesNotMatch(raw, /"status":"completed"/);
    if (model === 'gemini-http-error') {
      assert.equal(response.status, 400);
      assert.match(raw, /HTTP 400/);
      assert.match(raw, /Invalid tools\[0\] schema/);
      assert.doesNotMatch(raw, new RegExp(`${key}|${signature}`));
      assert.equal(calls.filter(call => call.model === model).length, 1);
    }
    pass(`${model} is not reported as successful completion`);
  }
  for (const model of ['gemini-eof', 'gemini-stream-error', 'gemini-bad-json']) {
    try {
      const result = await stream({ model, input: 'stream negative fixture' }, { session: model });
      await writeFile(join(root, `${model}-client-response.txt`), result.raw);
      assert.doesNotMatch(result.raw, /response\.completed/); assert.match(result.raw, /response\.(failed|incomplete)/);
      pass(`${model} never synthesizes a completed SSE turn`);
    } catch (error) {
      // These requests are independent. Preserve each failure and continue
      // cancellation/recovery/timeout checks rather than selecting a lucky run.
      caseFailures.push({ name: model, message: error.message, stack: error.stack });
      console.log(`FAIL ${model}: ${error.message}`);
    }
  }
  const controller = new AbortController();
  const pending = await post({ model: 'gemini-cancel', input: 'cancel fixture', stream: true }, { session: 'cancel', signal: controller.signal });
  await pending.body.getReader().read(); controller.abort();
  await deadline((async () => { while (!cancelledAtUpstream) await new Promise(resolve => setTimeout(resolve, 25)); })(), 8000);
  value = await json({ model: 'gemini-basic', input: 'after cancel' }, { session: 'after-cancel' }); assert.equal(outputText(value), text);
  pass('downstream cancellation closes the upstream stream and a subsequent request still succeeds');
  if (observeProductionTimeout) {
    console.log('RUN production 300-second stream idle timeout; no system clock or product threshold changes');
    const started = Date.now();
    const timeoutResult = await stream({ model: 'gemini-timeout', input: 'production read-timeout fixture' }, { session: 'read-timeout' }, /response\.output_text\.delta/, 330000);
    const elapsed = Date.now() - started;
    assert.ok(elapsed >= 295000 && elapsed <= 335000, `production read timeout observed after ${elapsed}ms`);
    assert.doesNotMatch(timeoutResult.raw, /response\.completed/); assert.match(timeoutResult.raw, /response\.failed/);
    value = await json({ model: 'gemini-basic', input: 'after read timeout' }, { session: 'after-read-timeout' }); assert.equal(outputText(value), text);
    productionTimeoutObserved = true;
    pass(`production read timeout fails the turn and permits recovery (${elapsed}ms)`);
  }

  async function assertNoSignatureOutsidePrivateStore(dir) {
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (entry.isSymbolicLink()) throw Error('Unexpected symlink in isolated fixture');
      if (entry.isDirectory()) await assertNoSignatureOutsidePrivateStore(path);
      else if (entry.isFile() && entry.name !== 'gemini-continuations.json') {
        assert.ok((await stat(path)).size <= 64 * 1024 * 1024, `Uninspected oversized file: ${entry.name}`);
        assert.equal((await readFile(path)).includes(Buffer.from(signature)), false, `opaque signature leaked outside private store: ${entry.name}`);
      }
    }
  }
  // Close the isolated process first so its exclusive lock file is released
  // and all capture buffers have flushed. No files are skipped for EBUSY.
  await app.stop();
  const traces = await readdir(join(root, 'traces'));
  const records = (await Promise.all(traces.filter(name => name.endsWith('.jsonl')).map(async name =>
    (await readFile(join(root, 'traces', name), 'utf8')).trim().split('\n').filter(Boolean).map(JSON.parse)))).flat();
  const rejected = records.find(record => record.request?.model === 'gemini-http-error');
  assert.equal(rejected?.upstream?.statusCode, 400);
  assert.equal(rejected?.response?.statusCode, 400);
  assert.match(rejected?.error ?? '', /Invalid tools\[0\] schema/);
  const diagnostics = (await readFile(join(root, 'logs/upstream-errors.jsonl'), 'utf8')).trim().split('\n').map(JSON.parse);
  assert.ok(diagnostics.some(record => record.protocol === 'gemini' && record.status === 400));
  pass('Gemini HTTP rejection retains the actual reason, status and failure Trace without replaying the request');
  await assertNoSignatureOutsidePrivateStore(root);
  pass('opaque signature is absent from traces, public continuations, logs and client files');
  assert.equal(caseFailures.length, 0, JSON.stringify(caseFailures));
  passed = true;
} catch (error) { failure = { message: error.message, stack: error.stack }; throw error; }
finally {
  releaseStream();
  try { await app.stop(); } finally {
    for (const socket of sockets) socket.destroy();
    await new Promise(resolve => upstream.close(resolve));
    const binaryBytes = await readFile(nativeTestBinary).catch(() => null);
    const receipt = { checkedUtc: new Date().toISOString(), level: 'P', passed, checks, caseFailures, failure,
      sandbox: root, binary: nativeTestBinary, binarySha256: binaryBytes ? createHash('sha256').update(binaryBytes).digest('hex') : null,
      requests: calls.length, realApiCalled: false, normalApplicationStarted: false, realClientConfigurationChanged: false,
      productionTimeoutRequested: observeProductionTimeout, productionTimeoutObserved,
      notCovered: ['real model/paid service', 'actual Codex/Claude CLI or Desktop consumption', 'VS Code extension-host consumption', ...(productionTimeoutObserved ? [] : ['real timeout at configured production threshold'])] };
    await writeFile(join(root, 'gemini-outbound-receipt.json'), JSON.stringify(receipt, null, 2) + '\n');
    console.log(JSON.stringify(receipt));
  }
}
