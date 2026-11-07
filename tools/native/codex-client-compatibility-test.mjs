// Current Codex client contracts; isolated catalogs, upstream and native thread.
import '../shared-core/codex-client-contract-test.mjs';
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {mkdtemp,realpath,mkdir,readFile,writeFile,rm,utimes,access} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import {WebSocket,WebSocketServer} from 'ws';
import {createHash} from 'node:crypto';
import {startNativeRpc} from './rpc-test-session.mjs';
const root=await mkdtemp(join(await realpath(tmpdir()),'xwx-codex-contract-'));
const checks=[],requests=[];let providerWindow;
const server=createServer(async(req,res)=>{
 res.setHeader('content-type','application/json');
 if(req.url.endsWith('/models')){res.end(JSON.stringify({data:[{id:'gpt-6.1-sol',...providerWindow?{context_window:providerWindow}:{}},{id:'codex-auto-review'},{id:'legacy-template'},{id:'unknown-template'}]}));return;}
 let text='';for await(const chunk of req)text+=chunk;const body=JSON.parse(text);requests.push(body);
 res.end(JSON.stringify({id:'response-'+requests.length,object:'response',status:'completed',model:body.model,output:body.input==='cached compact original'?[{type:'compaction',encrypted_content:'relay-cache-seal'}]:[{type:'message',role:'assistant',content:[{type:'output_text',text:'continued'}]}],usage:{input_tokens:1,output_tokens:1}}));
});server.listen(0,'127.0.0.1');await once(server,'listening');
const wss=new WebSocketServer({server});
wss.on('connection',socket=>socket.on('message',raw=>{const body=JSON.parse(raw.toString());requests.push(body);socket.send(JSON.stringify({type:'response.completed',response:{id:'ws-fixture',status:'completed',model:body.model,output:[]}}));}));
let app=startNativeRpc(root),home=join(root,'codex');let passed=false;
try{
 await app.rpc('getState');
 const native={models:[{slug:'gpt-6.1-sol',context_window:500000,model_messages:{instructions_template:'synthetic current native instructions',permissions:{fixture:true}}},{slug:'codex-auto-review',context_window:272000,model_messages:{instructions_template:'synthetic review instructions'},visibility:'hide'},{slug:'legacy-template',base_instructions:'synthetic legacy instructions'},{slug:'unknown-template',visibility:'list'}]};
 await writeFile(join(home,'models_cache.json'),JSON.stringify(native));
 const cap={version:1,modelsDev:[{providerId:'openai',modelId:'gpt-6.1-sol',canonicalModelId:'openai/gpt-6.1-sol',capability:{contextWindow:1050000}}]};
 await writeFile(join(root,'model-capabilities-cache.json'),JSON.stringify(cap));
 await app.rpc('saveProvider',{id:'relay',displayName:'Relay fixture',adapter:'responses',baseUrl:`http://127.0.0.1:${server.address().port}/v1`,bearerToken:'synthetic-key',codexModel:'gpt-6.1-sol'});
 await app.rpc('switchClientProvider',{client:'codex',providerId:'relay'});
 let entries=await app.rpc('fetchProviderModels',{providerId:'relay',refresh:true});
 let file=join(home,'xwx-deck-model-catalog.json');let published=JSON.parse(await readFile(file,'utf8')).models;
 for(const model of published)assert.ok(typeof model.base_instructions==='string'||typeof model.model_messages?.instructions_template==='string',model.slug);
 assert.deepEqual(published.find(x=>x.slug==='gpt-6.1-sol').model_messages,native.models[0].model_messages);
 assert.equal(published.find(x=>x.slug==='legacy-template').base_instructions,'synthetic legacy instructions');
 checks.push('all rows, including copied hidden native models and incomplete templates, retain a valid Codex instruction source');
 assert.equal(entries.find(x=>x.id==='gpt-6.1-sol').contextWindow,1050000);
 assert.equal(entries.find(x=>x.id==='gpt-6.1-sol').codexContextWindow,500000);
 assert.equal(published.find(x=>x.slug==='gpt-6.1-sol').context_window,500000);
 assert.equal(published.find(x=>x.slug==='gpt-6.1-sol').max_context_window,1050000);
 checks.push('models.dev capacity remains 1.05M while the current Codex default is 500K');
 native.models[0].context_window=600000;await writeFile(join(home,'models_cache.json'),JSON.stringify(native));
 entries=await app.rpc('fetchProviderModels',{providerId:'relay',refresh:false});assert.equal(entries.find(x=>x.id==='gpt-6.1-sol').codexContextWindow,600000);
 providerWindow=128000;entries=await app.rpc('fetchProviderModels',{providerId:'relay',refresh:true});assert.equal(entries.find(x=>x.id==='gpt-6.1-sol').codexContextWindow,600000);
 checks.push('client metadata refresh changes the default; relay capacity cannot override reference or client facts');
 providerWindow=undefined;
 const thread='00000000-0000-0000-0000-000000000061';await mkdir(join(home,'sessions'),{recursive:true});
 const rollout=join(home,'sessions/thread.jsonl');
 const history=[{type:'message',role:'developer',content:'old permissions'},{type:'message',role:'user',content:[{type:'input_text',text:'original context marker'}]},{type:'function_call',id:'foreign-item',call_id:'done-call',name:'read',arguments:'{}'},{type:'function_call_output',call_id:'done-call',output:'already completed'}];
 const source=[{type:'session_meta',payload:{id:thread,model_provider:'openai'}},
 ...Array.from({length:65},()=>({type:'event_msg',payload:{text:'x'.repeat(1024*1024)}})),
 {type:'response_item',payload:{role:'user',content:'superseded'.repeat(1024*1024)}},
 {type:'compacted',payload:{replacement_history:history.slice(0,2)}},
 ...history.slice(2).map(payload=>({type:'response_item',payload})),
 {type:'compacted',payload:{replacement_history:[{type:'compaction',encrypted_content:'official-exact-seal'}]}},
 {type:'compacted',payload:{replacement_history:[{role:'user',content:'future checkpoint must not leak'}]}}
 ].map(x=>JSON.stringify(x)+'\n').join('');await writeFile(rollout,source);
 const sourceHash=createHash('sha256').update(source).digest('hex');
 const historyUnchanged=async()=>assert.equal(createHash('sha256').update(await readFile(rollout)).digest('hex'),sourceHash);
 const db=new DatabaseSync(join(home,'state_5.sqlite'));db.exec('CREATE TABLE threads(id TEXT,rollout_path TEXT)');db.prepare('INSERT INTO threads VALUES(?,?)').run(thread,rollout);db.close();
 await app.rpc('switchClientProvider',{client:'codex',providerId:null});
 await writeFile(join(home,'config.toml'),`model_provider="openai"\nmodel="gpt-6.1-sol"\nopenai_base_url="http://127.0.0.1:${server.address().port}/backend-api"\n`);
 const auth='{"tokens":{"access_token":"synthetic-oauth"},"account_id":"synthetic-account"}';await writeFile(join(home,'auth.json'),auth);
 // This fixture deliberately replaces the managed file with an official route.
 // Explicitly accept that new baseline before testing the live relay handoff.
 await app.rpc('switchClientProvider',{client:'codex',providerId:null});
 // Explicit official selection clears old overrides. Reinstall only this isolated upstream fixture.
 await writeFile(join(home,'config.toml'),`model_provider="openai"\nmodel="gpt-6.1-sol"\nopenai_base_url="http://127.0.0.1:${server.address().port}/backend-api"\n`);
 let tracing=await app.rpc('toggleTracing',true);
 const post=(input,extra={})=>fetch(tracing.localBaseUrl+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-codex-thread-id':thread},body:JSON.stringify({model:'gpt-6.1-sol',input,...extra})});
 let initial=await post([{type:'compaction',encrypted_content:'official-exact-seal'},{role:'user',content:'official turn'}]);assert.equal(initial.status,200,await initial.clone().text());const first=await initial.json();assert.ok(JSON.stringify(requests.at(-1)).includes('official-exact-seal'));
 const own=await post([{role:'user',content:'same service delta'}],{previous_response_id:first.id});assert.equal(own.status,200,await own.clone().text());const second=await own.json();assert.equal(requests.at(-1).previous_response_id,first.id);
 checks.push('a >64 MiB thread with an opaque native checkpoint continues on the same service using its original response ID');
 await app.rpc('switchClientProvider',{client:'codex',providerId:'relay'});assert.equal((await app.rpc('getState')).localBaseUrl,tracing.localBaseUrl);
 let bridged=await post([{role:'user',content:'cross-service response continuation'}],{previous_response_id:second.id});assert.equal(bridged.status,200,await bridged.clone().text());await bridged.text();assert.equal(requests.at(-1).previous_response_id,undefined);assert.ok(JSON.stringify(requests.at(-1)).includes('original context marker'));assert.equal(requests.at(-1).input.filter(x=>x.content==='same service delta').length,1);assert.ok(!JSON.stringify(requests.at(-1)).includes('future checkpoint must not leak'));
 checks.push('cross-service response-ID continuation resolves its exact hashed native compact and preserves later deltas once');
 let r=await post([{type:'message',role:'developer',content:'current permissions'},{type:'compaction',encrypted_content:'official-exact-seal'},{role:'user',content:'continue same thread'}]);assert.equal(r.status,200,await r.clone().text());await r.text();
 const forwarded=requests.at(-1);assert.equal(forwarded.input.length,5);assert.ok(JSON.stringify(forwarded.input).includes('original context marker'));assert.ok(!JSON.stringify(forwarded).includes('official-exact-seal'));assert.equal(forwarded.input[0].content,'current permissions');assert.ok(!JSON.stringify(forwarded.input).includes('old permissions'));assert.equal(forwarded.input[2].id,undefined);assert.equal(forwarded.input[2].call_id,forwarded.input[3].call_id);await historyUnchanged();
 checks.push('Trace stays enabled through an official-to-relay switch on the same GPT 6.1 Sol thread; a pre-existing official compact resumes on the same indexed thread through a relay; original history and completed tool pairing are preserved');
 const count=requests.length;r=await post([{type:'compaction',encrypted_content:'unmatched-private-seal'},{role:'user',content:'continue'}]);assert.equal(r.status,400);assert.equal(requests.length,count);await r.text();
 checks.push('an unmatched compact is rejected before forwarding without inventing history or repeating a request');
 const cachedSeed=await (await post('cached compact original')).json();
 const continuationDir=join(root,'continuations',createHash('sha256').update('session:'+thread).digest('hex').slice(0,32));
 const compactFile=join(continuationDir,createHash('sha256').update(cachedSeed.id).digest('hex')+'.json');
 const stale=JSON.parse(await readFile(compactFile,'utf8'));stale.at=Date.now()-48*3600*1000;await writeFile(compactFile,JSON.stringify(stale));
 const oldTime=new Date(stale.at);await utimes(compactFile,oldTime,oldTime);
 const expired=join(continuationDir,'unreferenced.json');await writeFile(expired,'{}');await utimes(expired,oldTime,oldTime);
 await app.rpc('saveProvider',{id:'relay-second',displayName:'Second relay fixture',adapter:'responses',baseUrl:`http://127.0.0.1:${server.address().port}/v1`,bearerToken:'different-synthetic-key',codexModel:'gpt-6.1-sol'});
 await app.rpc('switchClientProvider',{client:'codex',providerId:'relay-second'});
 r=await post([{role:'user',content:'continue retained response'}],{previous_response_id:cachedSeed.id});assert.equal(r.status,200,await r.clone().text());await r.text();assert.ok(JSON.stringify(requests.at(-1)).includes('cached compact original'));await access(compactFile);await access(join(continuationDir,'owners.json'));await assert.rejects(access(expired));
 checks.push('a 48-hour-old active response and compact remain usable across services while unreferenced expired cache is removed');
 r=await post([{role:'developer',content:'latest relay instructions'},{role:'user',content:'cached compact original'},{type:'compaction',encrypted_content:'relay-cache-seal'},{role:'user',content:'cached continuation'}]);assert.equal(r.status,200,await r.clone().text());await r.text();assert.equal(requests.at(-1).input.filter(item=>item.content==='cached compact original').length,1);assert.ok(!JSON.stringify(requests.at(-1)).includes('relay-cache-seal'));
 assert.equal(requests.at(-1).input[0].content,'latest relay instructions');checks.push('a known Gateway compact replaces its retained prefix once after another relay switch and preserves current instructions');
 await app.stop();app=startNativeRpc(root);await app.rpc('getState');tracing=await app.rpc('toggleTracing',true);
 r=await post([{role:'user',content:'cached compact original'},{type:'compaction',encrypted_content:'relay-cache-seal'},{role:'user',content:'after process restart'}]);assert.equal(r.status,200,await r.clone().text());await r.text();assert.equal(requests.at(-1).input.filter(x=>x.content==='cached compact original').length,1);
 checks.push('the exact compact source and provenance survive process restart');
 const ws=new WebSocket(tracing.localBaseUrl.replace('http:','ws:')+'/v1/responses',{headers:{'x-codex-thread-id':thread}});await once(ws,'open');
 const reply=once(ws,'message');ws.send(JSON.stringify({type:'response.create',model:'gpt-6.1-sol',input:[{type:'compaction',encrypted_content:'official-exact-seal'},{role:'user',content:'websocket continuation'}]}));assert.equal(JSON.parse((await reply)[0].toString()).type,'response.completed');assert.ok(JSON.stringify(requests.at(-1)).includes('original context marker'));assert.ok(!JSON.stringify(requests.at(-1)).includes('official-exact-seal'));const closed=once(ws,'close');ws.close();await closed;
 checks.push('WebSocket restores the same exact checkpoint without changing the original history');
 const dashboard=await app.rpc('getDashboardUrl');const view=await(await fetch(dashboard+'api/state')).json();const traces=[];for(const session of view.sessions)traces.push(...(await(await fetch(dashboard+'api/session/'+session.id)).json()).traces);
 const restored=traces.find(t=>t.request.body.input?.at(-1)?.content==='continue same thread');assert.ok(restored);assert.ok(JSON.stringify(restored.request.body).includes('official-exact-seal'));assert.ok(!JSON.stringify(restored.upstream.requestBody).includes('official-exact-seal'));assert.ok(JSON.stringify(restored.upstream.requestBody).includes('original context marker'));await historyUnchanged();assert.equal(await readFile(join(home,'auth.json'),'utf8'),auth);
 checks.push('Trace separates original encrypted client input from restored upstream input; authorization and native history remain unchanged');
 await app.rpc('toggleTracing',false);passed=true;
 console.log(JSON.stringify({passed,checks,localUpstreamRequests:requests.length,scope:'P: actual native Gateway and indexed synthetic native thread; no production credentials or paid upstream',originalHistoryUnchanged:true}));
}finally{await app.stop();for(const socket of wss.clients)socket.terminate();await new Promise(r=>wss.close(r));server.closeAllConnections();await new Promise(r=>server.close(r));if(passed)await rm(root,{recursive:true,force:true});else console.error('Retained failed fixture: '+root)}
