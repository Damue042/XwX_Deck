// Strict, local Responses peers. No real client profile, login or paid upstream.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {once} from 'node:events';
import {mkdtemp,realpath,readFile,writeFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {WebSocket,WebSocketServer} from 'ws';
import {startNativeRpc} from './rpc-test-session.mjs';

const root=await mkdtemp(join(await realpath(tmpdir()),'xwx-encrypted-include-'));
const requests=[],checks=[];
const output=(body,id)=>({id,object:'response',status:'completed',model:body.model,output:body.toolFixture?[
 {type:'reasoning',id:'reason-'+id,summary:[],encrypted_content:'opaque-'+id},
 {type:'function_call',id:'item-'+id,call_id:'call-'+id,name:'read_fixture',arguments:'{}'},
]:[{type:'message',role:'assistant',content:[{type:'output_text',text:'local fixture reply'}]}],usage:{input_tokens:1,output_tokens:1}});
const reject=body=>{
 if(!Array.isArray(body.include)&&body.include!==undefined)return 'include must be an array';
 if(body.include?.some(x=>typeof x!=='string'))return 'include must contain strings';
 if(body.include?.includes('output.encrypted_content')&&!body.model.startsWith('official-'))return 'include value "output.encrypted_content" is not supported';
 if(body.include?.includes('reasoning.encrypted_content')&&body.model==='no-canonical')return 'include value "reasoning.encrypted_content" is not supported';
 if(body.include?.includes('future.unknown'))return 'unknown include';
};
const server=createServer(async(req,res)=>{
 let raw='';for await(const chunk of req)raw+=chunk;
 const body=JSON.parse(raw);requests.push(body);
 const error=reject(body);
 if(error){res.writeHead(400,{'content-type':'application/json'});res.end(JSON.stringify({error:{type:'invalid_request_error',message:error}}));return;}
 const response=output(body,'response-'+requests.length);
 if(body.stream){res.writeHead(200,{'content-type':'text/event-stream'});
  res.write('event: response.created\ndata: '+JSON.stringify({type:'response.created',response:{...response,status:'in_progress',output:[]}})+'\n\n');
  if(body.model==='broken-stream'){res.end('event: response.failed\ndata: '+JSON.stringify({type:'response.failed',response:{...response,status:'failed',error:{message:'synthetic interrupted stream'}}})+'\n\n');return;}
  res.end('event: response.completed\ndata: '+JSON.stringify({type:'response.completed',response})+'\n\n');
 }else{res.writeHead(200,{'content-type':'application/json'});res.end(JSON.stringify(response));}
});
server.listen(0,'127.0.0.1');await once(server,'listening');
const wss=new WebSocketServer({server});
wss.on('connection',socket=>socket.on('message',raw=>{
 const body=JSON.parse(raw.toString());requests.push(body);const error=reject(body);
 socket.send(JSON.stringify(error?{type:'error',error:{type:'invalid_request_error',message:error}}:{type:'response.completed',response:output(body,'ws-'+requests.length)}));
}));
const app=startNativeRpc(root);let passed=false;
try{
 await app.rpc('getState');
 await app.rpc('saveProvider',{id:'strict',displayName:'Strict local Responses',adapter:'responses',baseUrl:`http://127.0.0.1:${server.address().port}/v1`,bearerToken:'synthetic-not-a-secret',codexModel:'vendor/reasoner-a'});
 await app.rpc('switchClientProvider',{client:'codex',providerId:'strict'});
 let tracing=await app.rpc('toggleTracing',true);
 const post=(body,thread='encrypted-include-fixture')=>fetch(tracing.localBaseUrl+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-codex-thread-id':thread},signal:AbortSignal.timeout(15000),body:JSON.stringify({model:'vendor/reasoner-a',input:'synthetic user text',...body})});
 for(const model of ['vendor/reasoner-a','unrelated/code-b']){
  const include=['message.output_text.logprobs','output.encrypted_content','reasoning.encrypted_content','message.input_image.image_url'];
  const count=requests.length;const r=await post({model,include});assert.equal(r.status,200,await r.clone().text());await r.text();
  assert.equal(requests.length,count+1,'one upstream request, no retry');
  assert.deepEqual(requests.at(-1).include,include.filter(x=>x!=='output.encrypted_content'));
 }
 checks.push('two unrelated model IDs: remove only the private selector, keep canonical encrypted reasoning and other include entries; no retry');
 let r=await post({include:['output.encrypted_content'],stream:true});assert.equal(r.status,200);let stream=await r.text();assert.match(stream,/response.completed/);assert.deepEqual(requests.at(-1).include,[]);
 checks.push('SSE completes against a strict peer with a private-selector-only request');
 r=await post({stream:true,toolFixture:true,include:['output.encrypted_content','reasoning.encrypted_content'],tools:[{type:'function',name:'read_fixture',parameters:{type:'object',properties:{}}}]});assert.equal(r.status,200);const toolStream=await r.text();const completed=toolStream.split('\n').filter(line=>line.startsWith('data: ')).map(line=>JSON.parse(line.slice(6))).find(event=>event.type==='response.completed');assert.ok(completed);const first=completed.response;const state=first.output[0],call=first.output[1];
 const input=[state,call,{type:'function_call_output',call_id:call.call_id,output:'synthetic tool result'}];
 r=await post({input,previous_response_id:first.id,include:['output.encrypted_content','reasoning.encrypted_content']});assert.equal(r.status,200,await r.clone().text());await r.text();
 assert.deepEqual(requests.at(-1).input,input);assert.equal(requests.at(-1).previous_response_id,first.id);
 checks.push('streamed tool calls retain same-service encrypted reasoning byte-for-byte; tool call/result IDs and previous_response_id remain paired');
 const ws=new WebSocket(tracing.localBaseUrl.replace('http:','ws:')+'/v1/responses',{headers:{'x-codex-thread-id':'encrypted-include-ws'}});await once(ws,'open');
 const message=once(ws,'message',{signal:AbortSignal.timeout(15000)});ws.send(JSON.stringify({type:'response.create',model:'unrelated/code-b',input:'websocket fixture',include:['output.encrypted_content','reasoning.encrypted_content']}));assert.equal(JSON.parse((await message)[0].toString()).type,'response.completed');assert.deepEqual(requests.at(-1).include,['reasoning.encrypted_content']);
 const closed=once(ws,'close');ws.close();await closed;checks.push('WebSocket response.create uses the same compatibility boundary');
 for(const body of [{model:'no-canonical',include:['reasoning.encrypted_content']},{include:['future.unknown']},{include:['output.encrypted_content',17]}]){
  const count=requests.length;r=await post(body);assert.equal(r.status,400);await r.text();assert.equal(requests.length,count+1,'unsupported canonical/unknown/malformed requests are surfaced once, not retried or erased');assert.deepEqual(requests.at(-1).include,body.include);
 }
 checks.push('explicit canonical support rejection, unknown selector and malformed include remain visible; no success-by-retry');
 const count=requests.length;r=await post({model:'broken-stream',stream:true,include:['output.encrypted_content']});stream=await r.text();assert.match(stream,/response.failed/);assert.doesNotMatch(stream,/response.completed/);assert.equal(requests.length,count+1);
 checks.push('an upstream failed stream is not fabricated as completed and is not retried');
 const dashboard=await app.rpc('getDashboardUrl');const view=await(await fetch(dashboard+'api/state')).json();const traces=[];for(const session of view.sessions)traces.push(...(await(await fetch(dashboard+'api/session/'+session.id)).json()).traces);
 const trace=traces.find(t=>t.request?.body?.include?.includes('output.encrypted_content')&&t.upstream?.requestBody?.include?.includes('reasoning.encrypted_content'));
 assert.ok(trace,'Trace keeps the original request and actual upstream normalization');assert.ok(!trace.upstream.requestBody.include.includes('output.encrypted_content'));
 checks.push('Trace preserves original private selector and separately records the actual upstream request');
 await app.rpc('toggleTracing',false);
 const home=join(root,'codex');
 await writeFile(join(home,'config.toml'),`model_provider="openai"\nmodel="official-native"\nopenai_base_url="http://127.0.0.1:${server.address().port}/backend-api"\n`);
 await writeFile(join(home,'auth.json'),JSON.stringify({tokens:{access_token:'synthetic-oauth'},account_id:'synthetic-account'}));
 await app.rpc('switchClientProvider',{client:'codex',providerId:null,takeOverExternalConfig:true});
 const standard=await readFile(join(home,'config.toml'),'utf8');assert.match(standard,/model_provider\s*=\s*"openai"/);
 await writeFile(join(home,'config.toml'),'openai_base_url="http://127.0.0.1:'+server.address().port+'/backend-api"\n'+standard);
 tracing=await app.rpc('toggleTracing',true);
 const include=['output.encrypted_content','reasoning.encrypted_content'];
 r=await post({model:'official-native',input:[{type:'reasoning',id:'official-reasoning',summary:[],encrypted_content:'official-opaque'},{role:'user',content:'official fixture'}],include},'official-encrypted-include-fixture');assert.equal(r.status,200,await r.clone().text());await r.text();assert.deepEqual(requests.at(-1).include,include);assert.equal(requests.at(-1).input[0].encrypted_content,'official-opaque');
 checks.push('native official subscription keeps its private include contract and opaque state, independently of public API compatibility');
 await app.rpc('toggleTracing',false);passed=true;
 console.log(JSON.stringify({passed,checks,upstreamRequests:requests.length,scope:'P: offline synthetic RPC/HTTP/SSE/WebSocket only; no real client or upstream acceptance'}));
}finally{
 await app.stop();for(const socket of wss.clients)socket.terminate();await new Promise(r=>wss.close(r));server.closeAllConnections();await new Promise(r=>server.close(r));
 if(passed)await rm(root,{recursive:true,force:true});else console.error('Retained failed fixture: '+root);
}
