// Cold-start ownership partition: all profiles, credentials and servers synthetic.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {createServer as createTcpServer} from 'node:net';
import {once} from 'node:events';
import {mkdtemp,realpath,mkdir,readFile,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {WebSocket,WebSocketServer} from 'ws';
import {startNativeRpc} from './rpc-test-session.mjs';

const fixture=await mkdtemp(join(await realpath(tmpdir()),'xwx-desktop-auth-partition-'));
const ID='00000000-0000-4000-8000-000000157220',captures=[],results=[],contexts=[],held=[];
const upstream=createServer(async(req,res)=>{
 if(req.method==='GET'){captures.push({method:'GET',path:req.url,key:req.headers.authorization??req.headers['x-api-key']});res.setHeader('content-type','application/json');res.end(JSON.stringify({data:[{id:'claude-sonnet-fixture'},{id:'codex-fixture'}]}));return;}
 let raw='';for await(const c of req)raw+=c;const body=JSON.parse(raw||'{}');captures.push({path:req.url,key:req.headers.authorization??req.headers['x-api-key'],model:body.model});
 if(body.input==='held-independent-codex'){res.writeHead(200,{'content-type':'text/event-stream'});res.write('event: response.created\ndata: {"type":"response.created","response":{"id":"held","status":"in_progress","output":[]}}\n\n');held.push(res);return;}
 res.setHeader('content-type','application/json');res.end(JSON.stringify(req.url.includes('/anthropic')?{id:'message-fixture',type:'message',role:'assistant',model:body.model,content:[{type:'text',text:'fixture'}],stop_reason:'end_turn',usage:{input_tokens:1,output_tokens:1}}:{id:'response-fixture',object:'response',status:'completed',model:body.model,output:[],usage:{input_tokens:1,output_tokens:1}}));
});upstream.listen(0,'127.0.0.1');await once(upstream,'listening');const base=`http://127.0.0.1:${upstream.address().port}`;
const wss=new WebSocketServer({server:upstream});wss.on('connection',(socket,req)=>{captures.push({method:'UPGRADE',path:req.url,key:req.headers.authorization??req.headers['x-api-key']});socket.on('message',()=>socket.send(JSON.stringify({type:'response.completed',response:{id:'ws-fixture',status:'completed',output:[]}})));});
const put=async(p,v)=>{await mkdir(join(p,'..'),{recursive:true});await writeFile(p,typeof v==='string'?v:JSON.stringify(v));};
const object=async p=>JSON.parse(await readFile(p,'utf8'));
const snapshot=async paths=>Promise.all(paths.map(async path=>({path,source:await readFile(path,'utf8').catch(e=>{if(e.code==='ENOENT')return null;throw e})})));
const restore=async entries=>{for(const{path,source}of entries)if(source===null)await rm(path,{force:true});else await put(path,source);};
async function seed(name){
 const root=join(fixture,name.replaceAll(/[^A-Za-z0-9_.-]/g,'-')),app=startNativeRpc(root),f={root,app};contexts.push(f);
 f.configs=[join(root,'desktop/Claude/claude_desktop_config.json'),join(root,'desktop/Claude-3p/claude_desktop_config.json')];f.meta=join(root,'desktop/Claude-3p/configLibrary/_meta.json');f.profile=join(root,'desktop/Claude-3p/configLibrary',ID+'.json');f.ledger=join(root,'desktop-ledger.json');f.recovery=join(root,'gateway-recovery.json');f.codex=join(root,'codex/config.toml');
 await app.rpc('getState');
 await app.rpc('saveProvider',{id:'codex-a',displayName:'Synthetic Codex A',adapter:'responses',baseUrl:base+'/openai',bearerToken:'CODEX-A-SYNTHETIC',codexModel:'codex-fixture'});
 await app.rpc('saveProvider',{id:'codex-b',displayName:'Synthetic Codex B',adapter:'responses',baseUrl:base+'/openai',bearerToken:'CODEX-B-SYNTHETIC',codexModel:'codex-fixture'});
 await app.rpc('saveProvider',{id:'claude',displayName:'Synthetic Claude',adapter:'anthropic-messages',baseUrl:base+'/anthropic',bearerToken:'ORIGINAL-DESKTOP-SYNTHETIC',claudeModels:{sonnet:'claude-sonnet-fixture'}});
 await app.rpc('switchClientProvider',{client:'codex',providerId:'codex-a',takeOverExternalConfig:true});await app.rpc('switchClientProvider',{client:'claude',providerId:'claude',takeOverExternalConfig:true});await app.rpc('updateClaudeModels',{sonnet:'claude-sonnet-fixture'});
 for(const p of f.configs)await put(p,{deploymentMode:'1p',externalPreference:'keep'});await put(f.meta,{appliedId:'external-original',entries:[{id:'external-original',name:'User original'}]});await put(f.profile,{originalUserProperty:'keep'});await app.rpc('updateClaudeDesktopSync',true);
 f.paths=[...f.configs,f.meta,f.profile,f.ledger,f.recovery,f.codex,join(root,'claude/settings.json'),join(root,'claude-direct.json')];f.preGateway=await snapshot(f.paths);
 f.live=await app.rpc('toggleTracing',true);f.oldPort=Number(new URL(f.live.localBaseUrl).port);f.active=await snapshot(f.paths);f.profileObject=await object(f.profile);f.desktopModel=f.profileObject.inferenceModels[0].name;
 // Prove that the seeded Desktop endpoint/model is actually routable before
 // later asserting quarantine, so an unknown model cannot fake a negative.
 const proof=await fetch(f.live.localBaseUrl+'/claude-desktop/v1/messages',{method:'POST',headers:{'content-type':'application/json','x-api-key':f.profileObject.inferenceGatewayApiKey},body:JSON.stringify({model:f.desktopModel,max_tokens:8,messages:[{role:'user',content:'synthetic setup proof'}]})});assert.equal(proof.status,200,await proof.clone().text());await proof.text();
 return f;
}
async function cleanup(f){if(!f.app)return;try{await f.app.rpc('getState')}catch{await f.app.stop();f.app=null;return;}for(const item of held.splice(0))item.end();if(f.preGateway)await restore(f.preGateway.filter(entry=>entry.path!==f.recovery));await f.app.rpc('toggleTracing',false);await f.app.stop();f.app=null;}
async function run(name,fn){let f;const row={name,passed:false,actions:[]};try{f=await seed(name);await fn(f,row);row.passed=true;}catch(error){row.error=String(error);if(f?.app){row.state=await f.app.rpc('getState').catch(()=>null);await put(join(f.root,'failure.json'),{...row,files:await snapshot(f.paths)});}}finally{if(f)try{await cleanup(f)}catch(error){row.cleanupError=String(error);row.passed=false;}results.push(row);console.log(JSON.stringify(row));}}
async function cold(f,{recovery,mixed,occupied,occupiedHost='127.0.0.1'}){
 await f.app.rpc('toggleTracing',false);await f.app.rpc('updateClaudeDesktopSync',false);assert.equal((await f.app.rpc('getClaudeDesktopSync')).enabled,false);f.clean=await snapshot(f.paths);await f.app.stop();f.app=null;
 const probe=createTcpServer();probe.listen(f.oldPort,'127.0.0.1');await once(probe,'listening');await new Promise(r=>probe.close(r));
 // Snapshot materialization is deliberate test setup, not a process crash or
 // a normal-user migration. No application or listener remains at oldPort.
 const wanted=[...f.configs,f.meta,f.profile,f.ledger,...recovery?[f.recovery,f.codex]:[]];await restore(f.active.filter(e=>wanted.includes(e.path)));
 const profile=await object(f.profile);profile.inferenceGatewayApiKey='EXTERNAL-DESKTOP-SYNTHETIC';f.staleKey=profile.inferenceGatewayApiKey;await put(f.profile,profile);if(mixed){const first=await object(f.configs[0]);first.deploymentMode='1p';await put(f.configs[0],first);}
 if(occupied){f.unknown=createTcpServer(socket=>{f.unknownConnections=(f.unknownConnections??0)+1;socket.on('data',bytes=>{f.unknownDataBytes=(f.unknownDataBytes??0)+bytes.length;if(/ORIGINAL-DESKTOP-SYNTHETIC|EXTERNAL-DESKTOP-SYNTHETIC/.test(bytes.toString()))f.unknownCredentialTraffic=(f.unknownCredentialTraffic??0)+1;});socket.end();});f.unknown.listen(f.oldPort,occupiedHost);await once(f.unknown,'listening');}
 f.external=await snapshot([...f.configs,f.meta,f.profile]);f.critical=await snapshot([f.codex,join(f.root,'claude/settings.json'),...f.configs,f.meta,f.profile,f.recovery,f.ledger]);f.beforeColdCaptures=captures.length;f.app=startNativeRpc(f.root);const initial=await f.app.rpc('getState');assert.equal(initial.tracingEnabled,false);return initial;
}
async function preserveDesktop(f){
 for(const path of f.configs)assert.equal((await object(path)).externalPreference,'keep');
 assert.equal((await object(f.profile)).originalUserProperty,'keep');
 assert.ok((await object(f.meta)).entries.some(e=>e.id==='external-original'));
 assert.equal((await f.app.rpc('getClaudeDesktopSync')).enabled,false);
}
async function quarantine(f,live){
 const checks=[];
 for(const path of ['/claude-desktop/v1/models','/claude-desktop/v1/models?metadata=1','/claude-desktop/v1/messages','/v1/messages']){
  const before=captures.length,post=path.endsWith('/messages');const r=await fetch(live.localBaseUrl+path,{method:post?'POST':'GET',headers:{'content-type':'application/json','x-api-key':f.staleKey??f.profileObject.inferenceGatewayApiKey},...post?{body:JSON.stringify({model:f.desktopModel,max_tokens:8,messages:[{role:'user',content:'stale cached Desktop client'}]})}:{}});await r.text();checks.push({path,status:r.status,upstreamDelta:captures.length-before,passed:r.status>=400&&r.status<500&&captures.length===before});
 }
 for(const wsPath of ['/claude-desktop/v1/messages','/v1/messages']){const before=captures.length;const currentKey=f.staleKey??f.profileObject.inferenceGatewayApiKey;
 const ws=await new Promise(resolve=>{let settled=false;const socket=new WebSocket(live.localBaseUrl.replace('http:','ws:')+wsPath,{headers:{'x-api-key':currentKey}});const finish=result=>{if(settled)return;settled=true;clearTimeout(timer);if(socket.readyState===WebSocket.OPEN)socket.close();else if(socket.readyState===WebSocket.CONNECTING)socket.terminate();resolve(result);};const timer=setTimeout(()=>finish({status:0,reason:'bounded WS probe timed out'}),3000);socket.on('unexpected-response',(_req,r)=>{r.resume();finish({status:r.statusCode})});socket.on('open',()=>{socket.send(JSON.stringify({type:'response.create',model:f.desktopModel,input:'synthetic stale websocket'}));});socket.on('message',()=>finish({status:101}));socket.on('error',error=>finish({status:0,reason:String(error)}));socket.on('close',()=>finish({status:0,reason:'closed without explicit rejection'}));});
 checks.push({path:'WS '+wsPath,...ws,upstreamDelta:captures.length-before,passed:ws.status>=400&&ws.status<500&&captures.length===before});}return checks;
}
for(const variant of [{recovery:false,mixed:false},{recovery:true,mixed:false},{recovery:true,mixed:true},{recovery:true,mixed:false,occupied:true},{recovery:true,mixed:false,occupied:true,occupiedHost:'0.0.0.0'}]){
 await run('cold-'+JSON.stringify(variant),async(f,row)=>{
  row.initial=await cold(f,variant);
  for(let round=0;round<2;round++){
   await f.app.rpc('switchClientProvider',{client:'codex',providerId:round?'codex-a':'codex-b'});
   const live=await f.app.rpc('toggleTracing',true);assert.equal(live.tracingEnabled,true);await preserveDesktop(f);
   if(variant.occupied){assert.notEqual(Number(new URL(live.localBaseUrl).port),f.oldPort);assert.equal(f.unknown.listening,true);assert.equal(f.unknownCredentialTraffic??0,0);assert.equal(f.unknownDataBytes??0,0);}
   const response=await fetch(live.localBaseUrl+'/v1/responses',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({model:'codex-fixture',input:'synthetic independent Codex request'})});assert.equal(response.status,200);await response.text();
   const before=captures.length;const cli=await fetch(live.localBaseUrl+'/_xwx/claude/v1/messages',{method:'POST',headers:{'content-type':'application/json','x-api-key':'ORIGINAL-DESKTOP-SYNTHETIC'},body:JSON.stringify({model:'claude-sonnet-fixture',max_tokens:8,messages:[{role:'user',content:'explicit independent Claude CLI'}]})});assert.equal(cli.status,200);await cli.text();assert.equal(captures.length,before+1);
   const checks=await quarantine(f,live);assert.ok(checks.every(c=>c.passed),JSON.stringify(checks));(row.quarantine??=[]).push({round,checks});
   assert.equal((await f.app.rpc('toggleTracing',false)).tracingEnabled,false);await preserveDesktop(f);
   row.actions.push({round,action:'explicit choice completes, unrelated fields survive, stale Desktop ingress stays closed and independent CLI routes work',passed:true});
  }
  if(f.unknown){assert.equal(f.unknown.listening,true);assert.equal(f.unknownCredentialTraffic??0,0);await new Promise(r=>f.unknown.close(r));f.unknown=null;}
 });
}
await run('live-partial-dependency-stops-active-request',async(f,row)=>{
 const profile=await object(f.profile);profile.inferenceGatewayApiKey='EXTERNAL-DESKTOP-SYNTHETIC';await put(f.profile,profile);const before=await snapshot([...f.configs,f.meta,f.profile]);
 await f.app.rpc('switchClientProvider',{client:'codex',providerId:'codex-b'});assert.deepEqual(await snapshot([...f.configs,f.meta,f.profile]),before);
 const pending=await fetch(f.live.localBaseUrl+'/v1/responses',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({model:'codex-fixture',input:'held-independent-codex',stream:true})});assert.equal(pending.status,200);assert.ok((await f.app.rpc('getState')).activeRequests>0);
 assert.equal((await f.app.rpc('toggleTracing',false)).tracingEnabled,false);await pending.text();assert.equal((await f.app.rpc('getState')).activeRequests,0);
 assert.equal((await object(f.profile)).originalUserProperty,'keep');assert.equal((await f.app.rpc('toggleTracing',false)).tracingEnabled,false);
 row.actions.push({action:'Codex-only changes preserve Desktop, while explicit stop interrupts its active stream and restores direct routing',passed:true});
});
for(const f of contexts){if(f.unknown)await new Promise(r=>f.unknown.close(r));if(f.app)await cleanup(f);}
for(const socket of wss.clients)socket.close();await new Promise(r=>wss.close(r));upstream.closeAllConnections();await new Promise(r=>upstream.close(r));const passed=results.every(r=>r.passed);await put(join(fixture,'summary.json'),{passed,results,captures,scope:'P: synthetic cold-start recovery snapshots and loopback RPC only; no real profile, login, normal GUI or installer'});console.log(JSON.stringify({passed,fixture,results,captures:captures.length}));if(!passed)process.exitCode=1;
