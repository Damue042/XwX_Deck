// P only: real native HTTP/WS and Viewer API, disposable data and local upstream.
import assert from 'node:assert/strict';
import { mkdtemp, realpath, readFile, writeFile, readdir, rm } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createServer } from 'node:http';
import { once } from 'node:events';
import WebSocket, { WebSocketServer } from 'ws';
import { startNativeRpc } from './rpc-test-session.mjs';

const root = await mkdtemp(join(await realpath(tmpdir()), 'xwx-trace-compaction-'));
const prompt = 'You are performing a CONTEXT CHECKPOINT COMPACTION. Create a handoff summary for another LLM that will resume the task.';
const requests = [];
let serial = 0, app, failSummary = false, holdSummary = false;
const heldSummaries = [];
const reply = body => ({ id: `compact-fixture-${++serial}`, object: body.input?.at(-1)?.type === 'compaction_trigger' ? 'response.compaction' : 'response', status: 'completed', model: body.model,
  output: body.input?.at(-1)?.type === 'compaction_trigger'
    ? [{ type: 'compaction', encrypted_content: `opaque-native-${serial}` }]
    : [{ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'fixture handoff summary' }] }],
  usage: { input_tokens: 12, output_tokens: 4, total_tokens: 16 } });
const invalidTrigger = body => body.input?.some((item, index) => item?.type === 'compaction_trigger' && index !== body.input.length - 1);
const server = createServer(async (req, res) => {
  // This fixture is an upstream that explicitly advertises native compaction.
  if (req.method === 'GET' && req.url.endsWith('/models')) { res.setHeader('content-type', 'application/json'); res.end(JSON.stringify({ data: [{ id: 'fixture-model', supported_endpoints: ['/responses', '/responses/compact'] }] })); return; }
  const chunks = [];
  for await (const part of req) chunks.push(part);
  const body = JSON.parse(Buffer.concat(chunks).toString('utf8')); requests.push(body);
  if (body.stream !== true && Object.hasOwn(body, 'stream_options')) {
    res.writeHead(400, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ error: { message: "The 'stream_options' parameter is only allowed when 'stream' is enabled." } }));
    return;
  }
  if(body.input?.some(item=>item.internal_chat_message_metadata_passthrough?.content_item_metadata)){res.writeHead(400,{'content-type':'application/json'});res.end(JSON.stringify({error:{message:'Unknown parameter: internal_chat_message_metadata_passthrough.content_item_metadata'}}));return;}
  if (holdSummary && body.instructions?.startsWith('You are performing a CONTEXT CHECKPOINT COMPACTION. Summarize')) { heldSummaries.push(res);res.writeHead(200, {'content-type':'application/json'});res.write(' ');return; }
  if (failSummary && body.instructions?.startsWith('You are performing a CONTEXT CHECKPOINT COMPACTION. Summarize')) { res.writeHead(503, {'content-type':'application/json'});res.end(JSON.stringify({error:{message:'synthetic summary unavailable'}}));return; }
  if (invalidTrigger(body)) { res.writeHead(400, {'content-type':'application/json'});res.end(JSON.stringify({error:{message:"The 'compaction_trigger' item must be the final input item."}}));return; }
  res.setHeader('content-type', 'application/json'); res.end(JSON.stringify(reply(body)));
});
const wss = new WebSocketServer({ server });
wss.on('connection', ws => ws.on('message', raw => {
  const body = JSON.parse(raw); requests.push(body);
  if (invalidTrigger(body)) { ws.send(JSON.stringify({type:'error',error:{message:"The 'compaction_trigger' item must be the final input item."}}));return; }
  ws.send(JSON.stringify({ type: 'response.completed', response: reply(body) }));
}));
server.listen(0, '127.0.0.1'); await once(server, 'listening');
const checks = [];
const pass = name => { checks.push(name); console.log('PASS ' + name); };
try {
  app = startNativeRpc(root);
  await app.rpc('saveProvider', { id: 'compact-local', displayName: 'compact-local', adapter: 'responses', codexApiFormat: 'responses',
    baseUrl: `http://127.0.0.1:${server.address().port}/v1`, bearerToken: 'SYNTHETIC-COMPACT', codexModel: 'fixture-model' });
  await app.rpc('fetchProviderModels', { providerId: 'compact-local', refresh: true });
  await app.rpc('switchClientProvider', { client: 'codex', providerId: 'compact-local' });
  const gateway = (await app.rpc('toggleTracing', true)).localBaseUrl;
  const submitted = [];
  const post = async input => {
    const body = { model: 'fixture-model', input }; submitted.push(body);
    const response = await fetch(gateway + '/v1/responses', { method: 'POST', headers: {
      'content-type': 'application/json', 'x-codex-thread-id': 'compact-thread',
    }, body: JSON.stringify(body) });
    assert.equal(response.status, 200); await response.json();
  };
  await post([{ role: 'user', content: 'first request' }, { role: 'user', content: [{ type: 'input_text', text: prompt }] }]);
  await post([{ role: 'user', content: prompt }, { role: 'assistant', content: 'summary one' }, { role: 'user', content: 'continue one' }]);
  await post([{ role: 'assistant', content: 'summary one' }, { role: 'user', content: prompt }]);
  await post([{ role: 'user', content: prompt }, { role: 'assistant', content: 'summary two' }, { role: 'user', content: 'continue two' }]);
  await post([{ role: 'user', content: 'Explain this prompt: ' + prompt }]);
  const ws = new WebSocket(gateway.replace('http:', 'ws:') + '/v1/responses', { headers: { 'x-codex-thread-id': 'compact-thread' } });
  await once(ws, 'open');
  const received = once(ws, 'message');
  ws.send(JSON.stringify({ type: 'response.create', model: 'fixture-model', input: [{ role: 'user', content: prompt }] }));
  await received; const closed = once(ws, 'close'); ws.close(); await closed;
  let url = await app.rpc('getDashboardUrl');
  const sessions = (await (await fetch(url + 'api/state')).json()).sessions;
  const session = sessions.find(s => s.clientConversationKey === 'codex-cli:compact-thread'); assert.ok(session);
  const detail = await (await fetch(url + 'api/session/' + session.id)).json();
  assert.equal(detail.traces.length, 6);
  assert.deepEqual(detail.traces.map(t => t.compact === true), [true, false, true, false, false, true]);
  assert.ok(detail.traces.filter(t => t.compact).every(t => t.contextChanges.compactionMode === 'client-summary'));
  pass('two HTTP compactions and one WS compaction are marked; reuse and quoted prompts are not');
  for (let i = 0; i < submitted.length; i++) assert.deepEqual(detail.traces[i].request.body, submitted[i]);
  assert.equal(requests.length, 6, 'classification does not send extra requests');
  pass('classification preserves original client bodies and sends no additional generation');
  for (const id of ['compact-switch-a','compact-switch-b']) await app.rpc('saveProvider', {
    id,displayName:id,adapter:'responses',baseUrl:`http://127.0.0.1:${server.address().port}/v1`,bearerToken:'SYNTHETIC-SWITCH',codexModel:'fixture-model'
  });
  for (const id of ['compact-switch-a','compact-switch-b']) await app.rpc('fetchProviderModels', { providerId: id, refresh: true });
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-a'});
  const nativePost=async (body,thread='compact-switch-thread')=>{
    const response=await fetch(gateway+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-codex-thread-id':thread},body:JSON.stringify({model:'fixture-model',...body})});
    assert.equal(response.status,200,await response.clone().text());return response.json();
  };
  await nativePost({input:[{type:'message',role:'assistant',phase:'commentary',content:[{type:'output_text',text:'keep the actual message'}],internal_chat_message_metadata_passthrough:{content_item_metadata:{}}},{role:'user',content:'continue'}]});
  assert.ok(!requests.at(-1).input[0].internal_chat_message_metadata_passthrough);
  assert.equal(requests.at(-1).input[0].phase,'commentary');
  pass('private client rendering metadata is removed for strict API peers while message text and phase are preserved');
  const firstCompact=await nativePost({input:[{role:'user',content:'retain the original context'},{type:'compaction_trigger'}]});
  assert.equal(firstCompact.output[0].type,'compaction');
  const cacheFile=async id=>{
    const name=createHash('sha256').update(id).digest('hex')+'.json';
    for(const dir of await readdir(join(root,'continuations'))) {
      const file=join(root,'continuations',dir,name);try{await readFile(file);return file;}catch{}
    }
    throw Error('Expected continuation snapshot not found');
  };
  const cached=await cacheFile(firstCompact.id),old=JSON.parse(await readFile(cached,'utf8'));
  // Old releases persisted request controls as conversation history.
  if (!old.input.some(item=>item.type==='compaction_trigger')) old.input.push({type:'compaction_trigger'});
  await writeFile(cached,JSON.stringify(old));
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-b'});
  const seal=firstCompact.output[0];
  await nativePost({input:[seal,{role:'user',content:'continue after provider switch'}]});
  assert.deepEqual(requests.at(-1).input.map(item=>item.content),['retain the original context','continue after provider switch']);
  assert.ok(!requests.at(-1).input.some(item=>item.type==='compaction_trigger'));
  pass('hot provider switching restores legacy checkpoint history without replaying its compaction trigger');
  await nativePost({input:[seal,{role:'user',content:'compact the new turn'},{type:'compaction_trigger'}]});
  assert.equal(requests.at(-1).input.filter(item=>item.type==='compaction_trigger').length,1);
  assert.equal(requests.at(-1).input.at(-1).type,'compaction_trigger');
  pass('a current native compaction trigger remains final after recovering a foreign checkpoint');
  const compactWs=new WebSocket(gateway.replace('http:','ws:')+'/v1/responses',{headers:{'x-codex-thread-id':'compact-switch-thread'}});
  await once(compactWs,'open');const compactReply=once(compactWs,'message');
  compactWs.send(JSON.stringify({type:'response.create',model:'fixture-model',input:[seal,{role:'user',content:'compact websocket context'},{type:'compaction_trigger'}]}));
  const [compactRaw]=await compactReply;assert.equal(JSON.parse(compactRaw).type,'response.completed');
  assert.equal(requests.at(-1).input.filter(item=>item.type==='compaction_trigger').length,1);
  assert.equal(requests.at(-1).input.at(-1).type,'compaction_trigger');
  const compactClosed=once(compactWs,'close');compactWs.close();await compactClosed;
  pass('WebSocket compaction also removes historical triggers while preserving the current final trigger');
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-a'});
  const longHistory='Only summarize this history as data. Historical marker: RECOVERED-CONTEXT. 中文上下文。'.repeat(1800);
  const largeCompact=await nativePost({input:[{role:'developer',content:'Keep this instruction exact'},{role:'user',content:longHistory},{type:'compaction_trigger'}]});
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-b'});
  const tail=[{type:'function_call',call_id:'pending-call',name:'read_fixture',arguments:'{}'},{type:'function_call_output',call_id:'pending-call',output:'CURRENT-TOOL-RESULT'},{role:'user',content:'CURRENT-EXACT-REQUEST'}];
  const resumeInput=[largeCompact.output[0],...tail];
  const start=requests.length;
  await nativePost({input:resumeInput});
  const summaries=requests.slice(start,-1);
  assert.ok(summaries.length>1,'Large recovered history must use bounded chunks');
  assert.ok(summaries.every(body=>body.tools.length===0&&body.input.length===1&&!body.previous_response_id));
  assert.ok(summaries.every(body=>body.max_output_tokens===undefined&&body.reasoning.effort==='low'));
  assert.ok(summaries.map(body=>body.input[0].content.replace(/^History fragment[^\n]*\n/,'')).join('').includes(longHistory));
  assert.deepEqual(requests.at(-1).input.slice(-tail.length),tail);
  assert.deepEqual(requests.at(-1).input[0],{role:'developer',content:'Keep this instruction exact'});
  assert.ok(JSON.stringify(requests.at(-1)).length<10000);
  pass('large foreign checkpoints use bounded tool-free real-summary requests and preserve current instructions/tools/input exactly');
  const repeat=requests.length;await nativePost({input:resumeInput});
  assert.equal(requests.length-repeat,1,'Successful exact-prefix summaries are reused without extra model calls');
  const largeWs=new WebSocket(gateway.replace('http:','ws:')+'/v1/responses',{headers:{'x-codex-thread-id':'compact-switch-thread'}});
  await once(largeWs,'open');const largeReply=once(largeWs,'message');
  largeWs.send(JSON.stringify({type:'response.create',model:'fixture-model',input:resumeInput}));
  const [largeRaw]=await largeReply;assert.equal(JSON.parse(largeRaw).type,'response.completed');
  assert.deepEqual(requests.at(-1).input.slice(-tail.length),tail);
  const largeClosed=once(largeWs,'close');largeWs.close();await largeClosed;
  pass('HTTP retries and WebSocket continuations reuse the exact completed summary cache');
  const firstParents=(await(await fetch(url+'api/state')).json()).sessions.filter(session=>session.clientConversationKey.startsWith('codex-cli:portable-')).map(session=>session.clientConversationKey);
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-a'});
  const separateCompact=await nativePost({input:[{role:'developer',content:'Keep this instruction exact'},{role:'user',content:longHistory},{type:'compaction_trigger'}]},'compact-separate-thread');
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-b'});
  const separateStart=requests.length;await nativePost({input:[separateCompact.output[0],...tail]},'compact-separate-thread');
  assert.ok(requests.length-separateStart>2,'Identical text in another native thread must not reuse the first thread summary');
  const nextParents=(await(await fetch(url+'api/state')).json()).sessions.filter(session=>session.clientConversationKey.startsWith('codex-cli:portable-')).map(session=>session.clientConversationKey);
  assert.ok(nextParents.filter(key=>!firstParents.includes(key)).length>1,'Auxiliary summary Trace sessions must also stay separate');
  pass('identical history in different native threads uses separate summary caches and auxiliary Trace identities');
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-a'});
  const failedCompact=await nativePost({input:[{role:'user',content:longHistory+' different checkpoint'},{type:'compaction_trigger'}]});
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-b'});
  failSummary=true;
  const beforeFailure=requests.length;
  const failedResponse=await fetch(gateway+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-codex-thread-id':'compact-switch-thread'},body:JSON.stringify({model:'fixture-model',input:[failedCompact.output[0],{role:'user',content:'must not run on failed summary'}]})});
  assert.equal(failedResponse.status,502);assert.match(await failedResponse.text(),/HTTP 503/);
  assert.equal(requests.length-beforeFailure,1,'No original task or blind summary retry after a summary failure');
  assert.ok(JSON.parse(await readFile(await cacheFile(failedCompact.id),'utf8')).input.some(item=>item.content?.includes?.(longHistory)));
  failSummary=false;
  pass('summary failure preserves the original checkpoint, exposes the upstream status and never executes the main task');
  // Same Responses relay, but this model does not advertise /responses/compact.
  // A relay may answer the trigger as an ordinary turn; the Gateway summarizes.
  await app.rpc('saveProvider',{id:'compact-undeclared',displayName:'compact-undeclared',adapter:'responses',codexApiFormat:'responses',baseUrl:`http://127.0.0.1:${server.address().port}/v1`,bearerToken:'SYNTHETIC-UNDECLARED',codexModel:'undeclared-model'});
  await app.rpc('fetchProviderModels',{providerId:'compact-undeclared',refresh:true});
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-undeclared'});
  const undeclared=await nativePost({model:'undeclared-model',input:[{role:'user',content:'undeclared history'},{type:'compaction_trigger'}]},'compact-undeclared-thread');
  assert.deepEqual(undeclared.output.map(item=>item.type),['compaction']);
  assert.match(undeclared.output[0].encrypted_content,/^xwxc1:/);
  assert.equal(Buffer.from(undeclared.output[0].encrypted_content.slice(6),'base64').toString(),'fixture handoff summary');
  assert.ok(!requests.at(-1).input.some(item=>item.type==='compaction_trigger'));
  assert.equal(requests.at(-1).tools.length,0);
  const streamed=await fetch(gateway+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-codex-thread-id':'compact-undeclared-thread'},body:JSON.stringify({model:'undeclared-model',stream:true,stream_options:{reasoning_summary_delivery:'sequential_cutoff'},input:[{role:'user',content:'undeclared stream'},{type:'compaction_trigger'}]})});
  const streamedRaw=await streamed.text();
  assert.equal(streamed.status,200,streamedRaw);
  const completed=streamedRaw.split('\n').filter(line=>line.startsWith('data: ')).map(line=>JSON.parse(line.slice(6))).find(event=>event.type==='response.completed');
  assert.deepEqual(completed.response.output.map(item=>item.type),['compaction']);
  assert.equal(requests.at(-1).stream,false);
  assert.ok(!Object.hasOwn(requests.at(-1), 'stream_options'));
  const undeclaredTrace=(await(await fetch(url+'api/state')).json()).sessions.find(s=>s.clientConversationKey==='codex-cli:compact-undeclared-thread');
  const undeclaredDetail=await(await fetch(url+'api/session/'+undeclaredTrace.id)).json();
  assert.ok(undeclaredDetail.traces.every(t=>t.compact&&t.contextChanges.compactionMode==='gateway-summary'));
  pass('an undeclared third-party Responses model returns one synthesized compaction item over JSON and SSE without forwarding streaming options to the non-streaming summary');
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-a'});
  const heldCompact=await nativePost({input:[{role:'user',content:longHistory+' held summary'},{type:'compaction_trigger'}]});
  await app.rpc('switchClientProvider',{client:'codex',providerId:'compact-switch-b'});holdSummary=true;
  const heldRequest=fetch(gateway+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-codex-thread-id':'compact-switch-thread'},body:JSON.stringify({model:'fixture-model',input:[heldCompact.output[0],{role:'user',content:'do not run after stop'}]})}).then(response=>response.text(),error=>String(error));
  const deadline=Date.now()+5000;while(!heldSummaries.length&&Date.now()<deadline)await new Promise(resolve=>setTimeout(resolve,20));
  assert.ok(heldSummaries.length,'Expected a real pending summary response');
  const stopping=Date.now();await app.rpc('toggleTracing',false);assert.ok(Date.now()-stopping<3000,'Trace stop must not wait for the summarizer');
  await heldRequest;heldSummaries.forEach(response=>response.destroy());
  assert.ok(!requests.some(body=>body.input?.some(item=>item.content==='do not run after stop')));
  pass('stopping Trace interrupts a pending model summary and never forwards the waiting main task');
  await app.rpc('toggleTracing', false); await app.stop(); app = null;
  const file = join(root, 'traces', session.id + '.jsonl');
  const original = await readFile(file, 'utf8');
  const historical = original.trimEnd().split('\n').map(line => {
    const row = JSON.parse(line); delete row.compact;
    if (row.contextChanges) delete row.contextChanges.compactionMode;
    return JSON.stringify(row);
  }).join('\n') + '\n';
  await writeFile(file, historical); // Synthetic old-version fixture only.
  app = startNativeRpc(root); url = await app.rpc('getDashboardUrl');
  const reread = await (await fetch(url + 'api/session/' + session.id)).json();
  assert.deepEqual(reread.traces.map(t => t.compact === true), [true, false, true, false, false, true]);
  assert.equal(await readFile(file, 'utf8'), historical);
  pass('old missing markers are restored in the read view without rewriting historical JSONL');
  console.log(JSON.stringify({ evidenceLevel: 'P', checks: checks.length, passed: checks, realCompaction: 'pending' }));
} finally {
  await app?.stop(); for (const ws of wss.clients) ws.terminate(); wss.close(); server.closeAllConnections();
  await new Promise(resolve => server.close(resolve)); await rm(root, { recursive: true, force: true });
}
