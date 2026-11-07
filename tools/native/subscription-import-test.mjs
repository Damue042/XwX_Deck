// Real native discovery/import/Gateway with disposable local account files.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {mkdtemp,realpath,mkdir,writeFile,readFile,rm,rename} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {nativeTestBinary,clearFreshCompatibleFixture,writeCliFixture} from './test-support.mjs';
const root=await mkdtemp(join(await realpath(tmpdir()),'deck-subscription-import-'));
const fixtureRoot=await mkdtemp(join(await realpath(tmpdir()),'deck-subscription-import-cli-'));
const cli=await writeCliFixture(join(fixtureRoot,'codex-fixture'),`
const fs=require('node:fs'),path=require('node:path'),readline=require('node:readline');
readline.createInterface({input:process.stdin}).on('line',line=>{const q=JSON.parse(line);if(q.id===undefined)return;
const auth=JSON.parse(fs.readFileSync(path.join(process.env.CODEX_HOME,'auth.json'),'utf8'));
fs.writeFileSync(${JSON.stringify(join(root,'cli-refresh-present'))},String(Boolean(auth.tokens?.refresh_token)));
const result=q.method==='account/rateLimits/read'?{rateLimitsByLimitId:{codex:{planType:'pro',secondary:{usedPercent:30,windowDurationMins:10080,resetsAt:2000000000}}}}:{};
process.stdout.write(JSON.stringify({id:q.id,result})+'\\n');});
`);
const requests=[],checks=[];
const jwt=(email,extra={})=>'e30.'+Buffer.from(JSON.stringify({sub:email,email,name:email.split('@')[0],exp:2000000000,'https://api.openai.com/auth':{chatgpt_account_id:'workspace-'+email},...extra})).toString('base64url')+'.fixture';
const official=email=>({auth_mode:'chatgpt',tokens:{access_token:jwt(email,{version:1}),refresh_token:'NEVER-COPY-REFRESH-'+email,id_token:jwt(email),account_id:'workspace-'+email}});
const api=email=>({clientId:'magpie-client',hostId:'magpie-host',sub:email,email,idToken:jwt(email),access:jwt(email,{version:1}),refresh:'NEVER-COPY-API-REFRESH',expires:'2033-05-18T03:33:20Z',scopes:['chatgpt.tokens.use.direct']});
const server=createServer(async(req,res)=>{let raw='';for await(const c of req)raw+=c;requests.push({path:req.url,token:req.headers.authorization,workspace:req.headers['chatgpt-account-id']});res.setHeader('content-type','application/json');
 if(req.url.endsWith('/responses')){const response={id:'r-'+requests.length,object:'response',status:'completed',model:JSON.parse(raw).model,output:[{type:'message',role:'assistant',content:[{type:'output_text',text:'imported account works'}]}]};res.writeHead(200,{'content-type':'text/event-stream'});res.end('event: response.completed\ndata: '+JSON.stringify({type:'response.completed',response})+'\n\n');}
 else if(req.url.includes('/models'))res.end(JSON.stringify({models:[{slug:'model-import',visibility:'list'}],data:[{id:'model-import'}]}));
 else{res.writeHead(404);res.end('{}');}
});server.listen(0,'127.0.0.1');await once(server,'listening');const base='http://127.0.0.1:'+server.address().port;
let child,seq=0;const pending=new Map();
function start(){child=spawn(nativeTestBinary,['--rpc','--pilot-root',root,'--subscription-test-endpoint',base,'--official-chatgpt-test-cli',cli],{stdio:['pipe','pipe','inherit']});createInterface({input:child.stdout}).on('line',line=>{const v=JSON.parse(line);pending.get(v.requestId)?.(v);pending.delete(v.requestId)});}
const rpc=(method,...args)=>new Promise((resolve,reject)=>{const requestId=++seq,timer=setTimeout(()=>reject(Error(method+' timeout')),30000);pending.set(requestId,v=>{clearTimeout(timer);v.ok?resolve(v.result):reject(Error(v.error))});child.stdin.write(JSON.stringify({requestId,method,args})+'\n');});
async function stop(){const done=once(child,'exit');child.stdin.end();assert.equal((await done)[0],0);}
const pass=s=>{checks.push(s);console.log('PASS '+s);};
const accountsFile=join(root,'import-sources/.config/magpie/logins.json'),authFile=join(root,'codex/auth.json');
let rows=[{id:'official',agent:'codex',user:'official@example.test',on:true,auth:official('official@example.test')},{id:'api',agent:'chatgpt-api',user:'api@example.test',on:true,auth:api('api@example.test')},{id:'local',agent:'codex',user:'local@example.test',on:true,auth:official('local@example.test')}];
try{
 start();await clearFreshCompatibleFixture(rpc);await rpc('updateCodexEnhancements',{preserveOfficialLogin:false});await stop();await mkdir(join(root,'import-sources/.config/magpie'),{recursive:true});await mkdir(join(root,'codex'),{recursive:true});await writeFile(accountsFile,JSON.stringify(rows));const local=JSON.stringify(official('local@example.test'));await writeFile(authFile,local);start();
 const before=await rpc('getProviders');let preview=await rpc('previewConfigurationImport');let items=preview.sources.flatMap(s=>s.items);const discovered=items.filter(i=>i.accountKind&&i.status==='new');assert.equal(discovered.length,3);const localCandidate=discovered.find(i=>i.baseUrl==='local@example.test');assert.ok(localCandidate);const newAccounts=discovered.filter(i=>i!==localCandidate);assert.equal((await rpc('getSubscriptionAccounts')).accounts.filter(a=>a.authKind==='official').length,0);assert.ok(!JSON.stringify(preview).includes('NEVER-COPY'));assert.equal(requests.length,0);assert.equal(await readFile(authFile,'utf8'),local);pass('onboarding offers local official login and Magpie accounts as import candidates without enrolling detected logins or making vendor calls');
 const args=()=>({sources:preview.sources.map(({source,path})=>({source,path})),targetDigest:preview.targetDigest,fingerprints:newAccounts.map(i=>i.fingerprint)});
 rows[1].auth.access=jwt('api@example.test',{version:9});await writeFile(accountsFile,JSON.stringify(rows));await assert.rejects(rpc('importConfigurations',args()),/来源配置已变化/);assert.deepEqual(await rpc('getProviders'),before);rows[1].auth=api('api@example.test');await writeFile(accountsFile,JSON.stringify(rows));pass('a selected authorization changing after preview rejects the whole import without adding accounts');
 await rename(join(root,'settings.json'),join(root,'settings-test-original.json'));await mkdir(join(root,'settings.json'));await assert.rejects(rpc('importConfigurations',args()));assert.deepEqual(await rpc('getProviders'),before);assert.equal((await rpc('getSubscriptionAccounts')).accounts.filter(a=>a.importedLogin).length,0);await rm(join(root,'settings.json'),{recursive:true});await rename(join(root,'settings-test-original.json'),join(root,'settings.json'));pass('a failed write adds neither account registrations nor provider records');
 const result=await rpc('importConfigurations',args());assert.equal(result.addedAccounts.length,2);assert.deepEqual(result.providers.selected,before.selected);assert.equal(await readFile(authFile,'utf8'),local);assert.equal(await readFile(accountsFile,'utf8'),JSON.stringify(rows));assert.ok(!(await readFile(join(root,'settings.json'),'utf8')).includes('NEVER-COPY'));let snapshot=await rpc('getSubscriptionAccounts');const imported=snapshot.accounts.filter(a=>a.importedLogin);assert.equal(imported.length,2);assert.ok(imported.every(a=>a.status==='connected'&&a.sourceLogin==='authenticated'));const officialId=imported.find(a=>a.authKind==='official').id,apiId=imported.find(a=>a.authKind==='api').id;assert.ok(!imported.some(a=>a.email==='local@example.test'));pass('one local save imports both authorization groups without copying refresh tokens or changing the original login and selected service');
 preview=await rpc('previewConfigurationImport');const again=await rpc('importConfigurations',{sources:preview.sources.map(({source,path})=>({source,path})),targetDigest:preview.targetDigest,fingerprints:preview.sources.flatMap(s=>s.items).filter(i=>i.accountKind&&i.status==='existing').map(i=>i.fingerprint)});assert.equal(again.addedAccounts.length,0);assert.equal((await rpc('getSubscriptionAccounts')).accounts.filter(a=>a.importedLogin).length,2);pass('repeat detection/import deduplicates the same identity across saved and current logins');
 const quota=await rpc('getOfficialChatgptResetCredits',officialId);assert.equal(quota.quotaDetails.windows[0].windowSeconds,604800);assert.equal(quota.quota.remainingPercent,70);assert.equal(await readFile(join(root,'cli-refresh-present'),'utf8'),'false');assert.equal(await readFile(accountsFile,'utf8'),JSON.stringify(rows));pass('imported official quota uses access-only app-server credentials, never materializes the source refresh token and preserves the source file');
 async function send(id,group){await rpc('connectSubscriptionAccount',id);const provider=(await rpc('getProviders')).connections.find(p=>p.subscriptionAccountId===id);await rpc('switchClientProvider',{client:'codex',providerId:provider.id});await rpc('updateCodexConfig',{expectedProviderId:provider.id,compatibleModel:'model-import'});await rpc('setSubscriptionRouting',{platform:group,policy:{strategy:'fixed',fixedAccountId:id,accountOrder:[id],excludedAccountIds:[]}});const runtime=await rpc('toggleTracing',true);const res=await fetch(runtime.localBaseUrl+'/v1/responses',{method:'POST',headers:{'content-type':'application/json','x-session-id':'import-'+requests.length},body:JSON.stringify({model:'model-import',input:'fixture',stream:true,store:false})});const text=await res.text();assert.equal(res.status,200,text);assert.ok(text.includes('imported account works'));await rpc('toggleTracing',false);return requests.findLast(r=>r.path.endsWith('/responses'));}
 assert.equal((await send(officialId,'chatgpt-official')).workspace,'workspace-official@example.test');assert.equal((await send(apiId,'chatgpt')).token,'Bearer '+rows[1].auth.access);assert.ok(!requests.some(r=>r.path.includes('/wham/')));pass('both imported groups complete actual Gateway requests with the original account credentials and correct official account header; API has no quota probe');
 rows[1].auth.access=jwt('api@example.test',{version:2});await writeFile(accountsFile,JSON.stringify(rows));assert.equal((await send(apiId,'chatgpt')).token,'Bearer '+rows[1].auth.access);assert.equal(await readFile(accountsFile,'utf8'),JSON.stringify(rows));pass('a source token rotation is picked up on the next request without Deck rotating or writing source credentials');
 const originalApi=structuredClone(rows[1]);rows[1].auth=api('different@example.test');await writeFile(accountsFile,JSON.stringify(rows));snapshot=await rpc('getSubscriptionAccounts');assert.equal(snapshot.accounts.find(a=>a.id===apiId).status,'signed-out');assert.equal(snapshot.accounts.find(a=>a.id===apiId).sourceLogin,'unauthenticated');assert.match(snapshot.accounts.find(a=>a.id===apiId).sourceError,/其他账号/);rows[1]=originalApi;rows[0].auth.tokens.access_token=jwt('official@example.test',{exp:1});await writeFile(accountsFile,JSON.stringify(rows));snapshot=await rpc('getSubscriptionAccounts');assert.equal(snapshot.accounts.find(a=>a.id===officialId).status,'signed-out');assert.equal(snapshot.accounts.find(a=>a.id===officialId).sourceLogin,'unauthenticated');assert.match(snapshot.accounts.find(a=>a.id===officialId).sourceError,/过期/);pass('changed identity and expired authorization preserve the registration and provide source-login recovery instead of silently switching identities');
 rows[0].auth=official('official@example.test');const validRows=structuredClone(rows),selectedBefore=(await rpc('getProviders')).selected;
 for(const failure of ['lapsed','missing-token','removed']){
  rows=structuredClone(validRows);if(failure==='lapsed')rows[0].lapsed='explicit fixture expiry';else if(failure==='missing-token')rows[0].auth.tokens.access_token='';else rows=rows.filter(row=>row.id!=='official');
  await writeFile(accountsFile,JSON.stringify(rows));snapshot=await rpc('getSubscriptionAccounts');const account=snapshot.accounts.find(a=>a.id===officialId);assert.equal(account.status,'signed-out');assert.equal(account.sourceLogin,'unauthenticated');assert.ok(account.sourceError);
 }
 pass('explicit lapsed authorization, missing access token and removed bound account expose confirmed unauthenticated metadata without deleting the registration');
 for(const failure of ['unreadable','invalid-json','changed-schema']){
  if(failure==='unreadable')await rm(accountsFile);else await writeFile(accountsFile,failure==='invalid-json'?'{invalid fixture':'{}');
  snapshot=await rpc('getSubscriptionAccounts');const unknown=snapshot.accounts.filter(a=>a.importedLogin);assert.equal(unknown.length,2);assert.ok(unknown.every(a=>a.status==='signed-out'&&a.sourceLogin==='unknown'&&a.sourceError));
 }
 rows=structuredClone(validRows);rows[1].auth.scopes=[];await writeFile(accountsFile,JSON.stringify(rows));snapshot=await rpc('getSubscriptionAccounts');assert.equal(snapshot.accounts.find(a=>a.id===apiId).sourceLogin,'unknown','missing API permission does not prove that the source account is logged out');
 pass('unreadable source, invalid JSON, changed schema and API permission failures remain unknown instead of claiming an expired login');
 rows=structuredClone(validRows);await writeFile(accountsFile,JSON.stringify(rows));snapshot=await rpc('getSubscriptionAccounts');assert.deepEqual(snapshot.accounts.filter(a=>a.importedLogin).map(a=>a.id).sort(),[officialId,apiId].sort());assert.ok(snapshot.accounts.filter(a=>a.importedLogin).every(a=>a.status==='connected'&&a.sourceLogin==='authenticated'&&!a.sourceError));assert.deepEqual((await rpc('getProviders')).selected,selectedBefore);assert.equal(await readFile(accountsFile,'utf8'),JSON.stringify(rows));
 pass('restoring the same source credentials recovers authenticated metadata for both original registrations without changing the selected service or source file');
 rows[0].auth=official('official@example.test');await writeFile(accountsFile,JSON.stringify(rows));const sourceBefore=await readFile(accountsFile,'utf8');await stop();start();assert.equal((await rpc('getSubscriptionAccounts')).accounts.filter(a=>a.importedLogin).length,2);const count=requests.length;assert.equal((await rpc('signOutSubscriptionAccount',apiId)).unlinked,true);assert.equal(requests.length,count);assert.equal(await readFile(accountsFile,'utf8'),sourceBefore);assert.equal(await readFile(authFile,'utf8'),local);assert.ok(!(await rpc('getSubscriptionAccounts')).accounts.some(a=>a.id===apiId));pass('registrations survive restart; Remove only unlinks Deck and never revokes or changes the source login');
 preview=await rpc('previewConfigurationImport');const localItem=preview.sources.flatMap(s=>s.items).find(i=>i.accountKind==='official'&&i.baseUrl==='local@example.test'&&i.status==='new');assert.ok(localItem);const localResult=await rpc('importConfigurations',{sources:preview.sources.map(({source,path})=>({source,path})),targetDigest:preview.targetDigest,fingerprints:[localItem.fingerprint]});assert.equal(localResult.addedAccounts.length,1);assert.ok((await rpc('getSubscriptionAccounts')).accounts.some(a=>a.email==='local@example.test'&&a.importedLogin));assert.equal(await readFile(authFile,'utf8'),local);pass('the detected native official login joins the pool only after explicit import; its source login remains untouched');
 const manual=join(root,'manual-auth.json');await writeFile(manual,JSON.stringify(official('manual@example.test')));const manualPreview=await rpc('previewConfigurationImport',{sources:[{source:'auto',path:manual}]});assert.equal(manualPreview.sources[0].source,'codex-auth');assert.equal(manualPreview.sources[0].items[0].accountKind,'official');const manualResult=await rpc('importConfigurations',{sources:[{source:'auto',path:manual}],targetDigest:manualPreview.targetDigest,fingerprints:[manualPreview.sources[0].items[0].fingerprint]});assert.equal(manualResult.addedAccounts.length,1);assert.equal(await readFile(manual,'utf8'),JSON.stringify(official('manual@example.test')));pass('manual auth.json selection is recognized and imported as an official login reference without modifying that file');
 const nativeAccount=(await rpc('getSubscriptionAccounts')).accounts.find(a=>a.email==='local@example.test'&&a.importedLogin);
 await rpc('connectSubscriptionAccount',nativeAccount.id);
 let nativeProvider=(await rpc('getProviders')).connections.find(p=>p.subscriptionAccountId===nativeAccount.id);
 assert.equal(nativeProvider.codexNativeOfficial,true);
 await rpc('updateCodexEnhancements',{preserveOfficialLogin:true});
 const directSelection=await rpc('switchClientProvider',{client:'codex',providerId:nativeProvider.id});
 assert.ok(!directSelection.warning?.includes('需要开启 Trace'));
 assert.equal((await rpc('getState')).connectionNotice,undefined);
 assert.equal(await rpc('disableBreaksCodex'),false);
 let directModel=await rpc('updateCodexConfig',{expectedProviderId:nativeProvider.id,compatibleModel:'gpt-6.1-sol',modelContextWindow:500000});
 assert.equal(directModel.warning,undefined);assert.match(await readFile(join(root,'codex/config.toml'),'utf8'),/model\s*=\s*"gpt-6.1-sol"/);
 assert.match(await readFile(join(root,'codex/config.toml'),'utf8'),/model_context_window\s*=\s*500000/);
 await rpc('updateCodexConfig',{expectedProviderId:nativeProvider.id,compatibleModel:'gpt-6-luna',modelContextWindow:null});
 assert.ok(!(await readFile(join(root,'codex/config.toml'),'utf8')).includes('model_context_window'));
 assert.equal(await readFile(authFile,'utf8'),local);
 const directBeforeRestart=await readFile(join(root,'codex/config.toml'),'utf8');await stop();start();
 assert.equal((await rpc('getProviders')).selected.codex,nativeProvider.id);assert.equal((await rpc('getState')).connectionNotice,undefined);assert.equal(await readFile(join(root,'codex/config.toml'),'utf8'),directBeforeRestart);
 pass('an imported copy of the current native official login saves model/context directly, needs no Trace, preserves credentials and remains direct after restart');
 const externallySelectedModel='claude-opus-5-5';
 const externalConfig=(await readFile(join(root,'codex/config.toml'),'utf8')).replace(/model\s*=\s*"gpt-6-luna"/,`model = "${externallySelectedModel}"`);
 assert.notEqual(externalConfig,directBeforeRestart);
 await writeFile(join(root,'codex/config.toml'),externalConfig);
 const externalSnapshot=await rpc('getCodexConfig');
 assert.equal(externalSnapshot.mode,'official');
 assert.equal(externalSnapshot.officialModel,externallySelectedModel);
 assert.equal(externalSnapshot.model,externallySelectedModel);
 assert.equal(externalSnapshot.compatible.model,externallySelectedModel);
 assert.equal((await rpc('getProviders')).connections.find(p=>p.id===nativeProvider.id).codexModel,'gpt-6-luna');
 pass('native official account reads an externally selected ChatGPT model into the selected service snapshot without rewriting the saved provider choice');
 const claudeSelection=await rpc('switchClientProvider',{client:'claude',providerId:nativeProvider.id});
 assert.match(claudeSelection.warning,/需要开启 Trace/);await rpc('switchClientProvider',{client:'claude',providerId:null});
 await writeFile(authFile,JSON.stringify(official('changed-native@example.test')));
 assert.equal((await rpc('getProviders')).connections.find(p=>p.id===nativeProvider.id).codexNativeOfficial,false);
 assert.equal(await rpc('disableBreaksCodex'),true);assert.equal((await rpc('getState')).connectionNotice.action,'start-trace');
 await writeFile(authFile,local);assert.equal((await rpc('getProviders')).connections.find(p=>p.id===nativeProvider.id).codexNativeOfficial,true);
 const otherProvider=(await rpc('getProviders')).connections.find(p=>p.subscriptionAccountId===officialId);
 assert.equal(otherProvider.codexNativeOfficial,false);
 await rpc('updateCodexEnhancements',{preserveOfficialLogin:false});
 const otherSelection=await rpc('switchClientProvider',{client:'codex',providerId:otherProvider.id});assert.ok(!otherSelection.warning?.includes('需要开启 Trace'));assert.equal(await rpc('disableBreaksCodex'),false);assert.ok((await readFile(join(root,'codex/config.toml'),'utf8')).includes('--native-auth-token'));
 assert.equal(await readFile(authFile,'utf8'),local);
 pass('changed native identity and Claude conversion still require intervention; another official account uses native command authentication without overwriting the client login');
 await stop();console.log(JSON.stringify({passed:true,checks,scope:'synthetic accounts, real native import and local Gateway requests; no real account imported'}));
}finally{if(child?.exitCode===null)child.kill();server.closeAllConnections();server.close();await rm(root,{recursive:true,force:true});await rm(fixtureRoot,{recursive:true,force:true});}
