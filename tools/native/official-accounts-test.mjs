import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {mkdtemp,realpath,mkdir,writeFile,readFile,rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {nativeTestBinary,writeCliFixture,clearFreshCompatibleFixture} from './test-support.mjs';
const root=await mkdtemp(join(await realpath(tmpdir()),'deck-official-accounts-'));
const fixtureRoot=await mkdtemp(join(await realpath(tmpdir()),'deck-official-cli-'));
const requests=[];let mode='ok';
const jwt=email=>`e30.${Buffer.from(JSON.stringify({email,name:email.split('@')[0]})).toString('base64url')}.signature`;
const auth=id=>({auth_mode:'chatgpt',tokens:{access_token:'official-'+id,refresh_token:'refresh-'+id,id_token:jwt(id+'@example.test'),account_id:id},last_refresh:new Date().toISOString()});
const fixture=await writeCliFixture(join(fixtureRoot,'codex-fixture'),`
const fs=require('node:fs'),path=require('node:path'),readline=require('node:readline');
const root=${JSON.stringify(fixtureRoot)};const home=process.env.CODEX_HOME;const send=v=>process.stdout.write(JSON.stringify(v)+'\\n');
readline.createInterface({input:process.stdin}).on('line',line=>{const q=JSON.parse(line);fs.appendFileSync(path.join(root,'cli-calls'),JSON.stringify({method:q.method,params:q.method.includes('consume')?q.params:undefined})+'\\n');
 const reply=result=>send({id:q.id,result});
 if(q.method==='initialize'){reply({userAgent:'fixture'});return}if(q.method==='initialized')return;
 if(q.method==='account/login/start'){
  const id=fs.readFileSync(path.join(root,'login-id'),'utf8'),loginId='login-'+id;reply({type:'chatgpt',loginId,authUrl:'https://auth.openai.com/fixture'});if(id==='cancelled')return;
  setTimeout(()=>{const auth=(${auth.toString()})(id);fs.writeFileSync(path.join(home,'auth.json'),JSON.stringify(auth));send({method:'account/login/completed',params:{loginId,success:true}})},40);return;
 }
 if(q.method==='account/read'){reply({account:{type:'chatgpt',email:'fixture@example.test'},requiresOpenaiAuth:true});return}
 if(q.method==='account/rateLimits/read'){if(fs.existsSync(path.join(root,'rate-limits-401'))){send({id:q.id,error:{code:-32603,message:'HTTP 401 Unauthorized: token expired'}});return}reply({rateLimitsByLimitId:{codex:{limitId:'codex',primary:{usedPercent:25,windowDurationMins:300,resetsAt:2000000000},secondary:{usedPercent:60,windowDurationMins:10080,resetsAt:2000001000}}},rateLimitResetCredits:{availableCount:1,credits:[{id:'opaque-credit',status:'available',expiresAt:2000003000,title:'额度重置卡'}]}});return}
 if(q.method==='account/rateLimitResetCredit/consume'){reply({outcome:q.params.idempotencyKey==='11111111-1111-4111-8111-111111111111'?'alreadyRedeemed':'reset'});return}
 send({id:q.id,error:{code:-32601}});
});
function jwt(email){return 'e30.'+Buffer.from(JSON.stringify({email,name:email.split('@')[0]})).toString('base64url')+'.signature'}
`);
const server=createServer(async(req,res)=>{let body='';for await(const chunk of req)body+=chunk;requests.push({path:req.url,authorization:req.headers.authorization,account:req.headers['chatgpt-account-id']});res.setHeader('content-type','application/json');
 if(req.url.startsWith('/backend-api/codex/models')||req.url==='/v1/models'){res.end(JSON.stringify({models:[{slug:'model-a',visibility:'list'},{slug:'model-b',visibility:'list'}]}));return}
 if(req.url==='/backend-api/wham/usage'){res.end(JSON.stringify({rate_limit:{primary_window:{used_percent:12,limit_window_seconds:18000,reset_at:2000000000}}}));return}
 if(req.url==='/backend-api/codex/responses'||req.url==='/v1/responses'){
  if(mode==='quota'&&req.headers['chatgpt-account-id']==='second'){res.writeHead(429);res.end('{"error":{"code":"usage_limit_reached"}}');return}
  const response={id:'r-'+requests.length,object:'response',status:'completed',model:JSON.parse(body).model,output:[{type:'message',role:'assistant',content:[{type:'output_text',text:req.headers['chatgpt-account-id']??'api'}]}]};res.writeHead(200,{'content-type':'text/event-stream'});res.end('event: response.completed\ndata: '+JSON.stringify({type:'response.completed',response})+'\n\n');return;
 }res.writeHead(404);res.end('{}');});server.listen(0,'127.0.0.1');await once(server,'listening');const base=`http://127.0.0.1:${server.address().port}`;
let child,seq=0;const pending=new Map();
function start(){child=spawn(nativeTestBinary,['--rpc','--pilot-root',root,'--subscription-test-endpoint',base,'--official-chatgpt-test-cli',fixture],{stdio:['pipe','pipe','inherit'],env:{...process.env,XWX_DECK_TEST_SECURE_STORE:'1'}});createInterface({input:child.stdout}).on('line',line=>{const v=JSON.parse(line);pending.get(v.requestId)?.(v);pending.delete(v.requestId)})}
const rpc=(method,...args)=>new Promise((resolve,reject)=>{const requestId=++seq;const timer=setTimeout(()=>reject(Error('timeout '+method)),30000);pending.set(requestId,v=>{clearTimeout(timer);v.ok?resolve(v.result):reject(Error(v.error))});child.stdin.write(JSON.stringify({requestId,method,args})+'\n')});
async function stop(){const done=once(child,'exit');child.stdin.end();assert.equal((await done)[0],0)}
async function login(id,accountId=''){await writeFile(join(fixtureRoot,'login-id'),id);await rpc('beginSubscriptionSignIn',{platform:'chatgpt-official',...(accountId?{accountId}:{})});for(let i=0;i<100;i++){const snapshot=await rpc('getSubscriptionAccounts');if(snapshot.flow.status==='complete')return snapshot.flow.accountId;if(snapshot.flow.status==='failed')throw Error(snapshot.flow.error);await new Promise(r=>setTimeout(r,20))}throw Error('login failed')}
const checks=[];const pass=s=>{checks.push(s);console.log('PASS '+s)};
try{
 start();await clearFreshCompatibleFixture(rpc);await stop();await mkdir(join(root,'codex'),{recursive:true});const original=JSON.stringify({...auth('local'),OPENAI_API_KEY:'separate-api-key',extension:{keep:true}});await writeFile(join(root,'codex/auth.json'),original);await writeFile(join(root,'codex/config.toml'),'model_provider="openai"\nmodel="model-a"\n');
 await writeFile(join(root,'subscription-accounts.json'),JSON.stringify({hostId:'fixture-host',accounts:[{id:'api-a',label:'API',subject:'api-a',email:'api@example.test',clientId:'fixture',access:'api-a',refresh:'api-refresh',idToken:'fixture',scopes:['chatgpt.tokens.use.direct'],expires:2000000000}]}));
 start();assert.ok(!(await rpc('getSubscriptionAccounts')).accounts.some(a=>a.id==='official-chatgpt'));await rpc('connectSubscriptionAccount','official-chatgpt');const before=await rpc('getProviders');await writeFile(join(fixtureRoot,'login-id'),'cancelled');await rpc('beginSubscriptionSignIn',{platform:'chatgpt-official'});await rpc('cancelSubscriptionSignIn');assert.equal((await rpc('getSubscriptionAccounts')).flow.status,'cancelled');assert.equal((await rpc('getSubscriptionAccounts')).accounts.filter(a=>a.authKind==='official').length,1);const first=await login('first'),second=await login('second');assert.equal(await login('local'),'official-chatgpt');let snapshot=await rpc('getSubscriptionAccounts');assert.equal(snapshot.accounts.filter(a=>a.authKind==='official').length,3);assert.deepEqual(await rpc('getProviders'),before);assert.equal(await readFile(join(root,'codex/auth.json'),'utf8'),original);assert.ok(!/refresh-first|official-first|signature/.test(JSON.stringify(snapshot)));assert.ok(!JSON.stringify(snapshot.routing.chatgpt).includes(first));
 const saved=await readFile(join(root,'official-chatgpt-accounts.json'),'utf8');if(process.env.XWX_DECK_TEST_PRIVATE_STORE==='1'){assert.equal(JSON.parse(saved).nativeEncryptedDocument,undefined);assert.ok(saved.includes('refresh-first'));}else{assert.ok(JSON.parse(saved).nativeEncryptedDocument);assert.ok(!saved.includes('refresh-first'));}pass('official browser login adds multiple private accounts without replacing existing login or selected service');
 const limits=await rpc('refreshSubscriptionUsage',{platform:'chatgpt-official'});assert.equal(limits.accounts.find(a=>a.id===first).quota.remainingPercent,40);const credits=await rpc('getOfficialChatgptResetCredits',first);assert.equal(credits.quotaDetails.resetCredits[0].expiresAt,2000003000);assert.equal(credits.quotaDetails.resetCredits[0].id,'opaque-credit');assert.equal(await readFile(join(root,'codex/auth.json'),'utf8'),original);pass('official limits and actual card IDs/expiry stay attached to their account, API records receive no official allowance');
 const key='11111111-1111-4111-8111-111111111111';await assert.rejects(rpc('consumeOfficialChatgptResetCredit',{accountId:first,accountKey:'different-account',creditId:'opaque-credit',idempotencyKey:key}),/登录已变化/);for(let i=0;i<2;i++)assert.equal((await rpc('consumeOfficialChatgptResetCredit',{accountId:first,accountKey:credits.accountKey,creditId:'opaque-credit',idempotencyKey:key})).outcome,'alreadyRedeemed');const consumed=(await readFile(join(fixtureRoot,'cli-calls'),'utf8')).trim().split('\n').map(JSON.parse).filter(c=>c.method==='account/rateLimitResetCredit/consume');assert.equal(consumed.length,2);assert.ok(consumed.every(c=>c.params.creditId==='opaque-credit'&&c.params.idempotencyKey===key));pass('explicit reset uses exact opaque card ID and reuses the idempotency key on retry, synthetic only');
 for(const id of [first,second,'api-a'])await rpc('connectSubscriptionAccount',id);let providers=await rpc('getProviders');const chosen=providers.connections.find(p=>p.subscriptionAccountId===first);await rpc('switchClientProvider',{client:'codex',providerId:chosen.id});await rpc('updateCodexConfig',{expectedProviderId:chosen.id,compatibleModel:'model-a'});const runtime=await rpc('toggleTracing',true);
 const save=(strategy,order,fixedAccountId='')=>rpc('setSubscriptionRouting',{platform:'chatgpt-official',policy:{strategy,accountOrder:order,fixedAccountId,excludedAccountIds:[]}});
 const send=async(session,model='model-a')=>{const res=await fetch(runtime.localBaseUrl+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-session-id':session},body:JSON.stringify({model,input:'fixture',stream:true,store:false})});assert.equal(res.status,200,await res.clone().text());await res.text();return requests.findLast(r=>r.path==='/backend-api/codex/responses')};
 await save('exhaust',[second,first,'official-chatgpt']);assert.equal((await send('sticky')).account,'second');await save('exhaust',[first,second,'official-chatgpt']);assert.equal((await send('sticky')).account,'second');assert.equal((await send('fresh')).account,'first');assert.ok(!requests.some(r=>r.path==='/v1/responses'));pass('priority order controls real Gateway request/account headers while existing conversation affinity survives reorder; API never enters official fallback');
 await save('balanced',[second,first]);assert.equal((await send('round-1')).account,'second');assert.equal((await send('round-2')).account,'first');assert.equal((await send('round-3')).account,'local');
 await save('fixed',[second,first],'first-missing').then(()=>assert.fail('invalid fixed')).catch(e=>assert.match(e.message,/策略/));await save('fixed',[second,first],first);assert.equal((await send('fixed','model-b')).account,'first');pass('round-robin order includes every added account and fixed selection ignores visual ordering, two actual model payloads accepted');
 await assert.rejects(rpc('setSubscriptionRouting',{platform:'chatgpt',policy:{strategy:'fixed',fixedAccountId:first,accountOrder:[first],excludedAccountIds:[]}}),/策略/);
 for(let i=0;i<150&&(await rpc('getState')).activeRequests!==0;i++)await new Promise(r=>setTimeout(r,20));
 assert.equal((await rpc('getState')).activeRequests,0,'completed HTTP bodies must release Gateway leases before idle stop');
 await rpc('toggleTracing',false);await stop();start();snapshot=await rpc('getSubscriptionAccounts');assert.deepEqual(snapshot.routing['chatgpt-official'].accountOrder,[second,first]);assert.deepEqual(snapshot.accounts.find(a=>a.id===first).quotaDetails.windows,limits.accounts.find(a=>a.id===first).quotaDetails.windows);assert.equal(snapshot.accounts.find(a=>a.id===first).quotaCached,true);assert.equal(snapshot.accounts.find(a=>a.id===first).quota,undefined);assert.equal(await readFile(join(root,'codex/auth.json'),'utf8'),original);assert.deepEqual(JSON.parse(await readFile(join(root,'native-cli-work.json'),'utf8')),[]);await rpc('signOutSubscriptionAccount',second);assert.ok(!(await rpc('getSubscriptionAccounts')).accounts.some(a=>a.id===second));await assert.rejects(rpc('signOutSubscriptionAccount','official-chatgpt'),/重新确认/);
 const local=(await rpc('getSubscriptionAccounts')).accounts.find(a=>a.id==='official-chatgpt');await assert.rejects(rpc('signOutSubscriptionAccount',{accountId:local.id,accountKey:'wrong'}),/重新确认/);assert.equal(await readFile(join(root,'codex/auth.json'),'utf8'),original);
 const changed={...JSON.parse(original),tokens:{...JSON.parse(original).tokens,id_token:jwt('other-user@example.test')}};await writeFile(join(root,'codex/auth.json'),JSON.stringify(changed));await assert.rejects(rpc('signOutSubscriptionAccount',{accountId:local.id,accountKey:local.accountKey}),/重新确认/);assert.deepEqual(JSON.parse(await readFile(join(root,'codex/auth.json'),'utf8')),changed);await writeFile(join(root,'codex/auth.json'),original);
 const selected=await rpc('getProviders');assert.equal(selected.connections.find(provider=>provider.subscriptionAccountId===local.id).codexNativeOfficial,true);
 const settingsBeforeSharedSignOut = await readFile(join(root,'settings.json'));
 const result=await rpc('signOutSubscriptionAccount',{accountId:local.id,accountKey:local.accountKey});assert.equal(result.localCredentialsCleared,true);assert.equal(result.revoked,false);assert.deepEqual(JSON.parse(await readFile(join(root,'codex/auth.json'),'utf8')),{OPENAI_API_KEY:'separate-api-key',extension:{keep:true}});
 const afterSignOut=await rpc('getProviders');assert.deepEqual(afterSignOut,{...selected,connections:selected.connections.filter(provider=>provider.subscriptionAccountId!==local.id)});
 assert.deepEqual(await readFile(join(root,'settings.json')),settingsBeforeSharedSignOut);
 assert.ok((await rpc('getSubscriptionAccounts')).accounts.some(a=>a.id===first));assert.ok(!(await rpc('getSubscriptionAccounts')).accounts.some(a=>a.id===local.id));pass('explicit shared-login sign-out preserves settings and other accounts, rejects changed identity and removes the signed-out connection from the menu');
 await writeFile(join(fixtureRoot,'rate-limits-401'),'1');
 await assert.rejects(rpc('refreshSubscriptionUsage',{platform:'chatgpt-official'}),/登录已失效/);
 assert.equal((await rpc('getSubscriptionAccounts')).accounts.find(a=>a.id===first).status,'signed-out');
 await stop();start();
 assert.equal((await rpc('getSubscriptionAccounts')).accounts.find(a=>a.id===first).status,'signed-out');
 await rm(join(fixtureRoot,'rate-limits-401'),{force:true});
 assert.equal(await login('first',first),first);
 assert.equal((await rpc('getSubscriptionAccounts')).accounts.find(a=>a.id===first).status,'connected');
 pass('Deck-managed official account flips to persistent signed-out on auth expiry and recovers via in-place re-login');
 await stop();console.log(JSON.stringify({passed:true,checks,scope:'real native RPC/app-server transport/Gateway, synthetic accounts and upstream only; no real login or reset consumed'}));
}finally{if(child?.exitCode===null)child.kill();server.close();await rm(root,{recursive:true,force:true});await rm(fixtureRoot,{recursive:true,force:true})}
