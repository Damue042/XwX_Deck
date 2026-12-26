// Actual ChatGPT model page/selectors. The native snapshot may be official while
// a subscription is selected and Trace is stopped; it must not pick the write target.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';
import {execFileSync} from 'node:child_process';
import esbuild from 'esbuild';
import {JSDOM} from 'jsdom';
const base=resolve(import.meta.dirname,'../..');
const dom=new JSDOM('<!doctype html><div id="root"></div>',{url:'https://deck.test/'});
for(const name of ['window','document','navigator','HTMLElement','HTMLInputElement','HTMLButtonElement','Element','Node','DocumentFragment','ShadowRoot','MutationObserver','Event','CustomEvent','MouseEvent','localStorage'])Object.defineProperty(globalThis,name,{configurable:true,value:name==='window'?dom.window:dom.window[name]});
globalThis.getComputedStyle=dom.window.getComputedStyle.bind(dom.window);
globalThis.requestAnimationFrame=dom.window.requestAnimationFrame=cb=>setTimeout(()=>cb(performance.now()),0);
globalThis.cancelAnimationFrame=dom.window.cancelAnimationFrame=clearTimeout;
globalThis.ResizeObserver=dom.window.ResizeObserver=class{observe(){} unobserve(){} disconnect(){}};
dom.window.HTMLElement.prototype.scrollIntoView=()=>{};
globalThis.PointerEvent=dom.window.PointerEvent=dom.window.MouseEvent;
globalThis.IS_REACT_ACT_ENVIRONMENT=true;
dom.window.matchMedia=()=>({matches:false,addEventListener(){},removeEventListener(){}});
const require=createRequire(resolve(base,'package.json'));
const React=require('react'),{act}=React,{createRoot}=require('react-dom/client');
const notices=[],writes=[],checks=[],closedToasts=[],noticeActions=[],noticeActionClients=[],configOpens=[],providerOpens=[];const providerId='subscription-fixture';
let saved={mode:'official',officialModel:'deepseek-v4-pro',compatible:{model:'deepseek-v4-pro',baseUrl:'https://api.openai.com/v1',bearerToken:''},configOwnership:'deck',modelCatalogSource:'none'};
let hold=null,readHold=null,fail=false,mismatch=false,clientWindow;
const deferred=()=>{let resolve,reject;const promise=new Promise((r,j)=>{resolve=r;reject=j});return{promise,resolve,reject}};
const bridge={modelClients:['codex'],runtime:{tracingEnabled:false,clients:[]},codexConfig:saved,codexEnhancements:{},providers:{active:{codex:providerId,claude:null},connections:[{id:'official-configured',displayName:'Official_fixture',subscriptionAccountId:'official-chatgpt-fixture',baseUrl:'https://api.openai.com/v1',adapter:'responses',codexApiFormat:'responses',claudeModels:{}},{id:providerId,displayName:'Fixture_e740eed2',subscriptionAccountId:'account',baseUrl:'https://api.openai.com/v1',adapter:'responses',codexApiFormat:'responses',claudeModels:{}}]},modelCatalog:[],patch:()=>{},api:{
 getCodexConfig:async()=>readHold?readHold.promise:structuredClone(saved),
 getProviders:async()=>structuredClone(bridge.providers),
 fetchModels:async()=>['gpt-6.1-sol','gpt-6-luna'].map(id=>({id,vendor:'OpenAI',protocols:['openai-responses'],clients:['codex'],...(clientWindow&&id==='gpt-6.1-sol'?{contextWindow:1050000,codexContextWindow:clientWindow,capabilitySources:{contextWindow:'models.dev'}}:{})})),
 updateCodexConfig:async input=>{writes.push(input);if(hold)await hold.promise;if(fail)throw Error('External configuration changed');if(mismatch)return structuredClone(saved);saved={...saved,officialModel:input.expectedProviderId===null?input.officialModel:saved.officialModel,compatible:{...saved.compatible,model:input.expectedProviderId===null?saved.compatible.model:input.compatibleModel},modelContextWindow:input.modelContextWindow??undefined,traceRequired:!bridge.runtime.tracingEnabled,warning:bridge.runtime.tracingEnabled?undefined:'模型选择已保存，需要开启 Trace 后用于客户端请求。'};return structuredClone(saved);},
 getOfficialChatgptAccount:async()=>({id:"official-chatgpt",label:"本机官方登录",email:"official@example.test",status:"connected",quotaDetails:{windows:[],httpStatus:200}}),
 switchClientProvider:async({providerId:id})=>{bridge.providers={...bridge.providers,active:{...bridge.providers.active,codex:id}};return bridge.providers;},
 getModelServices:async()=>({}),
 getCodexEnhancements:async()=>({}),getClaudeModels:async()=>({}),setupWebsites:{}
}};
globalThis.__codexModelFixture={bridge,notices,closedToasts,noticeActions,noticeActionClients,configOpens,providerOpens,confirmations:[],confirmResult:true};
const entry=resolve(base,'src/renderer/features/models/ModelsPage.tsx');
const result=await esbuild.build({stdin:{contents: `export { CodexEnhancements as OfficialLoginEnhancements } from './src/renderer/features/models/CodexEnhancements'; export { ConfirmDialogProvider } from './src/renderer/components/ui/confirm-dialog'; export { TraceRecoveryActions } from './src/renderer/features/shell/TraceRecoveryActions'; export { ModelsPage } from './src/renderer/features/models/ModelsPage'; export { ModelPicker } from './src/renderer/features/models/ModelPicker'; export { ProviderConnectionChecks } from './src/renderer/features/settings/ProviderConnectionChecks'; export { OfficialChatgptAccount } from './src/renderer/features/models/OfficialChatgptAccount'; export { ProviderPicker } from './src/renderer/features/models/ProviderPicker';`,resolveDir:base,loader:'tsx'},bundle:true,platform:'node',format:'cjs',write:false,alias:{'@':resolve(base,'src/renderer')},external:['react','react/*','react-dom','react-dom/*'],plugins:[{name:'fixtures',setup(build){
 if(process.argv.includes('--baseline'))build.onLoad({filter:/ModelsPage\.tsx$/},()=>({contents:execFileSync('git',['show','HEAD:src/renderer/features/models/ModelsPage.tsx'],{cwd:base,encoding:'utf8'}),loader:'tsx',resolveDir:resolve(entry,'..')}));
 build.onResolve({filter:/^\.\/(CodexEnhancements|ClaudeEnhancements|GatewayClientModels|compatibleQuota)$/},args=>({path:args.path.slice(2),namespace:'empty'}));
 build.onLoad({filter:/.*/,namespace:'empty'},args=>({contents:args.path==='CodexEnhancements'?'export const CodexEnhancements=props=>{globalThis.__codexModelFixture.enhancementsProps=props;return null;};':`export const ${args.path}=()=>null;`}));
 build.onResolve({filter:/^@\/(bridge\/store|lib\/i18n|lib\/toast|components\/ui\/confirm-dialog)$/},args=>args.path==='@/components/ui/confirm-dialog'&&args.importer.endsWith('CodexEnhancements.tsx')?{path:resolve(base,'src/renderer/components/ui/confirm-dialog.tsx')}:{path:args.path,namespace:'fixture'});
 build.onLoad({filter:/.*/,namespace:'fixture'},args=>({contents:args.path.endsWith('i18n')?'export const t=(s,...args)=>s.replace(/\\{(\\d+)\\}/g,(_,n)=>args[n]??_);export const useLanguage=()=>{};export const getLanguage=()=>"zh-CN";':args.path.endsWith('store')?'export const useBridge=()=>globalThis.__codexModelFixture.bridge;':args.path.endsWith('confirm-dialog')?'export const useConfirm=()=>async input=>{globalThis.__codexModelFixture.confirmations.push(input);return globalThis.__codexModelFixture.confirmResult;};':`export const showToast=(...v)=>globalThis.__codexModelFixture.notices.push(['toast',...v]);export const openBackups=()=>{};export const openDiagnosticFeedback=()=>{};export const showErrorToast=(...v)=>globalThis.__codexModelFixture.notices.push(['error',...v]);export const showLifecycleNotice=(...v)=>globalThis.__codexModelFixture.notices.push(['lifecycle',...v]);export const clearLifecycleNotice=()=>{};export const closeToast=id=>globalThis.__codexModelFixture.closedToasts.push(id);export const setLifecycleActionsBusy=()=>{};export const TRACE_ACTION_EVENT='trace-action';export const openConfiguration=(trigger,tab,platform)=>globalThis.__codexModelFixture.configOpens.push({tab,platform:platform??null});export const openProviderSettings=(id,opts)=>globalThis.__codexModelFixture.providerOpens.push({id,stayOnPage:opts?.stayOnPage===true});export const runNoticeAction=(action,clientId)=>{globalThis.__codexModelFixture.noticeActions.push(action);globalThis.__codexModelFixture.noticeActionClients.push({action,clientId:clientId??null});};export const REPAIR_CODEX_CONFIG_EVENT='repair';export const RESTORE_CLIENT_CONFIG_EVENT='restore';`}));
}}]});
const mod={exports:{}};new Function('require','module','exports',result.outputFiles[0].text)(require,mod,mod.exports);
const root=createRoot(document.getElementById('root'));
const render=active=>act(async()=>root.render(React.createElement(React.Fragment,null,React.createElement(mod.exports.TraceRecoveryActions),React.createElement(mod.exports.ModelsPage,{active}),React.createElement(mod.exports.OfficialChatgptAccount,{active:!active,manage:true}))));
const button=()=>document.querySelector('[data-codex-model] button');
const pass=name=>{checks.push(name);console.log('PASS '+name)};
async function wait(test,label){for(let n=0;n<100;n++){await act(async()=>new Promise(r=>setTimeout(r,10)));if(test())return}throw Error(label+' '+document.body.textContent)}
async function choose(label,inspect){await act(async()=>button().click());await wait(()=>[...document.querySelectorAll('[role="option"]')].some(e=>e.textContent.includes(label)),'open '+label);inspect?.();await act(async()=>{const option=[...document.querySelectorAll('[role="option"]')].find(e=>e.textContent.includes(label));const down=new MouseEvent('pointerdown',{bubbles:true,button:0,buttons:1});Object.defineProperty(down,'pointerType',{value:'mouse'});option.dispatchEvent(down);option.click()});}
try{
 await render(true);await wait(()=>button()&&!button().disabled,'initial model');
 assert.equal(document.querySelectorAll('.models-switch [role="tab"]').length,0);
 assert.equal(document.querySelector('#models-single-client').textContent,'ChatGPT');
 assert.equal(document.querySelector('#client-panel-codex').getAttribute('role'),'region');
 assert.equal(document.querySelector('#client-panel-codex').getAttribute('aria-labelledby'),'models-single-client');
 assert.ok(document.querySelector('#addModelClient.models-manage-clients'));
 await act(async()=>document.querySelector('#addModelClient').click());
 assert.deepEqual(configOpens.at(-1),{tab:'clients',platform:null});
 pass('one client has a named region and inline + client-management entry without a redundant tab switcher');
 saved={...saved,compatible:{...saved.compatible,model:'claude-opus-5-5'}};
 await act(async()=>window.dispatchEvent(new Event('focus')));
 await wait(()=>button().textContent.includes('claude-opus-5-5'),'external ChatGPT model selection refreshes on window focus');
 saved={...saved,compatible:{...saved.compatible,model:'gpt-6.1-terra'}};
 document.documentElement.dataset.nativeWindowActive='true';
 await act(async()=>window.dispatchEvent(new Event('xwx:native-window-focus')));
 await wait(()=>button().textContent.includes('gpt-6.1-terra'),'external ChatGPT model selection refreshes on native window activation');
 pass('returning from ChatGPT refreshes the selected default model from config.toml through browser and native window activation');
 saved={...saved,compatible:{...saved.compatible,model:'deepseek-v4-pro'}};
 await render(false);await render(true);await wait(()=>button().textContent.includes('deepseek-v4-pro'),'initial fixture restored after focus refresh');
 const originalFetchModels=bridge.api.fetchModels,originalSaved=structuredClone(saved);
 bridge.providers.connections.push({id:'gemini-fixture',displayName:'Gemini fixture',adapter:'gemini',baseUrl:'https://gemini.example.test/v1beta',subscriptionAccountId:'',claudeModels:{}});
 bridge.providers.active.codex='gemini-fixture';
 bridge.api.fetchModels=async()=>[{id:'gemini-fixture-model',vendor:'Google',protocols:['gemini'],clients:['codex']}];
 await render(true);await wait(()=>button()&&!button().disabled,'Gemini provider loaded');
 await choose('gemini-fixture-model');await wait(()=>writes.at(-1)?.compatibleModel==='gemini-fixture-model'&&!button().disabled,'Gemini model saved');
 assert.equal(writes.at(-1).expectedProviderId,'gemini-fixture');
 assert.ok(button().textContent.includes('gemini-fixture-model'));
 pass('ChatGPT model picker includes native Gemini catalog entries and saves the explicit Gemini model');
 bridge.providers.active.codex=providerId;bridge.api.fetchModels=originalFetchModels;saved=originalSaved;
 await render(true);await wait(()=>button()&&!button().disabled,'original provider restored');
 const routeOriginalWrite=bridge.api.updateCodexConfig,routeOriginalSaved=structuredClone(saved);
 const routeProvider=bridge.providers.connections.find(p=>p.id===providerId),routeOriginalProvider=structuredClone(routeProvider);
 const routeCases=[
  {reason:'preserve-official-login',required:true,direct:true,wire:'responses'},
  {reason:'none',required:false,direct:true,wire:'responses'},
  {reason:'protocol-conversion',required:true,direct:false,wire:'chat-completions',otherWarning:'真实配置警告仍需处理'},
  {reason:'subscription-authentication',required:true,direct:false,wire:'responses'},
 ];
 let routeSelection=0;
 for(const route of routeCases)for(const tracingEnabled of [false,true]){
  bridge.runtime.tracingEnabled=tracingEnabled;
  bridge.codexEnhancements={preserveOfficialLogin:route.reason==='preserve-official-login'};
  const model=routeSelection++%2===0?'gpt-6.1-sol':'gpt-6-luna';
  const fact={traceRequired:route.required,reason:route.reason,directSupported:route.direct,model,wire:route.wire};
  routeProvider.clientRoutes={codex:fact};
  bridge.api.updateCodexConfig=async input=>{
   writes.push(input);saved={...saved,compatible:{...saved.compatible,model:input.compatibleModel},traceRequired:route.required,
    traceRequirementReason:route.reason,directSupported:route.direct,model,wire:route.wire,
    tracePrerequisiteWarning:route.required&&!route.otherWarning,
    warning:route.otherWarning??(route.required?'模型选择已保存，需要开启 Trace 后用于客户端请求。':undefined)};return structuredClone(saved);
  };
  await render(true);const start=notices.length,beforeWrites=writes.length;
  await choose(model,()=>{
   if(route.reason==='preserve-official-login')assert.ok(![...document.querySelectorAll('.model-choice-positioner .model-note-badge')].some(badge=>badge.textContent==='保留官方登录'),'model menu must not annotate an application login setting');
  });await wait(()=>writes.length===beforeWrites+1&&!button().disabled,'route save '+route.reason);
  assert.equal(writes.at(-1).expectedProviderId,providerId);assert.equal(writes.at(-1).compatibleModel,model);
  const notice=notices.slice(start).findLast(n=>n[0]==='toast');assert.ok(notice,'saved route notice');
  const shouldStart=route.required&&!tracingEnabled;
  assert.equal(notice[4]?.actionProps?.children==='开启 Trace',shouldStart,route.reason+' trace='+tracingEnabled+' must match actual route requirement');
  if(shouldStart){
   assert.equal(notice[1],'模型已保存，开启 Trace 后可用');
   const beforeAction=noticeActions.length;notice[4].actionProps.onClick();
   assert.deepEqual(noticeActions.slice(beforeAction),['start-trace'],'visible action starts Trace without changing login preference');
  }
  if(route.otherWarning)assert.ok(notice[4]?.description?.includes(route.otherWarning),'real configuration warning must survive both Trace states');
  if(route.reason==='preserve-official-login'&&!tracingEnabled){
   assert.match(notice[4]?.description??'',/保留官方登录/);assert.match(notice[4]?.description??'',/直连/);
   assert.doesNotMatch(notice[4]?.description??'',/协议不同/);
   assert.ok(notice[4].description.startsWith('当前开启了“保留官方登录”'));
   assert.doesNotMatch(notice[4].description,/保持官方登录/);
  }
  if(route.reason==='preserve-official-login'){
   assert.ok(!button().textContent.includes('保留官方登录'));
   bridge.codexEnhancements={preserveOfficialLogin:false};await render(true);
   assert.ok(!button().textContent.includes('保留官方登录'),'turning login preservation off must not expose a stale provider route as a model badge');
  }
 }
 // Trace can finish starting while a model save is still in flight.
 bridge.runtime.tracingEnabled=false;
 const delayedModel=routeSelection%2===0?'gpt-6.1-sol':'gpt-6-luna';
 const delayedSave=deferred();
 bridge.api.updateCodexConfig=async input=>{writes.push(input);await delayedSave.promise;return {...saved,
  compatible:{...saved.compatible,model:input.compatibleModel},modelContextWindow:input.modelContextWindow??undefined,
  model:input.compatibleModel,traceRequired:true,traceRequirementReason:'preserve-official-login',directSupported:true,
  tracePrerequisiteWarning:true,warning:'模型选择已保存，需要开启 Trace 后用于客户端请求。'};};
 await render(true);const delayedNotices=notices.length,delayedWrites=writes.length;
 await choose(delayedModel);await wait(()=>writes.length===delayedWrites+1,'delayed model save entered');
 bridge.runtime.tracingEnabled=true;await render(true);await act(async()=>delayedSave.resolve());
 await wait(()=>!button().disabled,'model save completed after Trace start');
 assert.ok(!notices.slice(delayedNotices).some(n=>n[4]?.actionProps?.children==='开启 Trace'));
 assert.ok(closedToasts.includes('model-trace-prerequisite')&&closedToasts.includes('trace-start-prerequisite'));
 pass('Trace activation clears old start actions and a late model-save result cannot reintroduce them');
 bridge.runtime.tracingEnabled=false;bridge.api.updateCodexConfig=routeOriginalWrite;saved=routeOriginalSaved;
 delete routeProvider.clientRoutes;Object.assign(routeProvider,routeOriginalProvider);
 await render(false);await render(true);await wait(()=>button()&&!button().disabled,'original model fixture restored');
 pass('native route facts distinguish direct access, identity policy, protocol conversion and authentication across Trace states without provider-brand guesses');
 const originalSwitch=bridge.api.switchClientProvider;const resumeSwitches=[];
 saved = {...saved, officialCodexPathMissing: true};
 await render(false); await render(true);
 const reapply = () => [...document.querySelectorAll('#client-panel-codex button')].find(b => b.textContent === '重新应用当前服务');
 await wait(reapply, 'missing official path action');
 assert.match(document.getElementById('client-panel-codex').textContent, /缺少 \/codex.*404/);
 bridge.api.switchClientProvider = async input => {
   assert.deepEqual(input, {client: 'codex', providerId});
   saved = {...saved, officialCodexPathMissing: false};
   return bridge.providers;
 };
 await act(async () => reapply().click());
 await wait(() => !reapply() && button() && !button().disabled, 'corrected path warning disappears');
 pass('missing official subscription path explains the 404 and reapplies the selected service');
 bridge.api.switchClientProvider=async input=>{resumeSwitches.push(input);saved={...saved,configOwnership:'deck'};return {...bridge.providers,warning:'旧会话连接已更新。请等待当前回答结束后重启 Codex，再打开原会话继续。'}};
 saved={...saved,configOwnership:'external'};await render(false);await render(true);
 const adopt=()=>[...document.querySelectorAll('#client-panel-codex button')].find(b=>b.textContent==='接管当前服务');
 await wait(()=>adopt(),'same-service adoption entry');
 const confirmationsBefore = globalThis.__codexModelFixture.confirmations.length;
 globalThis.__codexModelFixture.confirmResult=false;await act(async()=>adopt().click());
 await wait(()=>!adopt(),'explicit selection completed without confirmation');
 assert.equal(globalThis.__codexModelFixture.confirmations.length, confirmationsBefore);
 assert.deepEqual(resumeSwitches,[{client:'codex',providerId}]);
 globalThis.__codexModelFixture.confirmResult=true;
 assert.ok(notices.some(n=>n[4]?.description?.includes('重启 Codex')));
 bridge.api.switchClientProvider=originalSwitch;
 pass('external resume configuration applies the selected service directly without another confirmation');

 const directProvider=bridge.providers.connections.find(p=>p.id===providerId);
 directProvider.codexNativeAuth=true;directProvider.codexModel='gpt-6.1-sol';
 const routeSnapshotRead=bridge.api.getProviders;let freshRouteReads=0,routeWrites=0,committedRouteWarning;
 const freshNativeRoute=()=>{const fresh=structuredClone(bridge.providers);fresh.connections.find(p=>p.id===providerId).clientRoutes={codex:{traceRequired:false,reason:'none',directSupported:true,model:'gpt-6.1-sol',wire:'responses'}};return fresh;};
 bridge.api.getProviders=async()=>{freshRouteReads++;return freshNativeRoute();};
 bridge.api.switchClientProvider=async()=>{routeWrites++;saved={...saved,configOwnership:'deck'};return {...bridge.providers,traceRequired:true,tracePrerequisiteWarning:!committedRouteWarning,warning:committedRouteWarning??'选择已保存，需要开启 Trace 后用于客户端请求。'};};
 saved={...saved,configOwnership:'external'};await render(false);await render(true);await wait(()=>adopt(),'adopt native service');
 const stalePrerequisiteStart=notices.length;
 await act(async()=>adopt().click());await wait(()=>!adopt(),'native adoption completed');
 assert.ok(!notices.slice(stalePrerequisiteStart).some(n=>n[4]?.description?.includes('需要开启 Trace')||n[4]?.actionProps?.children==='开启 Trace'));
 assert.ok(freshRouteReads>0,'catalog completion must re-read backend route facts');
 saved={...saved,configOwnership:'external'};await render(false);await render(true);await wait(()=>adopt(),'route read failure adoption');
 committedRouteWarning='旧会话连接已更新，请重启客户端。';
 bridge.api.getProviders=async()=>{throw Error('isolated route read failed');};
 const routeFailureStart=notices.length;
 await act(async()=>adopt().click());await wait(()=>!adopt(),'write remains committed after failed route read');
 const routeFailure=notices.slice(routeFailureStart).find(n=>n[0]==='error'&&n[1]==='服务已保存，连接方式暂未读取');assert.ok(routeFailure);
 assert.ok(routeFailure[2].message.includes(committedRouteWarning),'route-read failure retains the committed configuration warning');
 assert.ok(!notices.slice(routeFailureStart).some(n=>n[4]?.actionProps?.children==='开启 Trace'));
 const writesBeforeRouteRetry=routeWrites;bridge.api.getProviders=async()=>freshNativeRoute();
 await act(async()=>routeFailure[4].actionProps.onClick());await wait(()=>notices.some(n=>n[1]==='连接方式已读取'),'route read retry succeeds');
 assert.equal(routeWrites,writesBeforeRouteRetry,'route read retry must not rewrite the saved selection');
 assert.ok(notices.findLast(n=>n[1]==='连接方式已读取')[4].description.includes(committedRouteWarning));
 saved={...saved,configOwnership:'external'};await render(false);await render(true);await wait(()=>adopt(),'stale route adoption');
 bridge.api.getProviders=async()=>{const fresh=freshNativeRoute();fresh.connections.find(p=>p.id===providerId).clientRoutes.codex.model='wrong-model';return fresh;};
 const staleRouteStart=notices.length;await act(async()=>adopt().click());await wait(()=>!adopt(),'stale route write stays committed');
 const staleRoute=notices.slice(staleRouteStart).find(n=>n[1]==='服务已保存，连接方式仍在更新');assert.ok(staleRoute);
 assert.ok(staleRoute[4].description.includes(committedRouteWarning));assert.notEqual(staleRoute[4]?.actionProps?.children,'开启 Trace');
 const writesBeforeStaleRetry=routeWrites,readsCompletedBeforeStaleRetry=notices.filter(n=>n[1]==='连接方式已读取').length;bridge.api.getProviders=async()=>freshNativeRoute();
 await act(async()=>staleRoute[4].actionProps.onClick());await wait(()=>notices.filter(n=>n[1]==='连接方式已读取').length===readsCompletedBeforeStaleRetry+1,'stale route reread');
 assert.equal(routeWrites,writesBeforeStaleRetry);
 bridge.api.getProviders=routeSnapshotRead;
 bridge.api.switchClientProvider=originalSwitch;directProvider.codexNativeAuth=false;delete directProvider.codexModel;
 pass('fresh native catalog metadata supersedes a Trace prerequisite returned before the catalog was loaded');

 bridge.modelClients=['claude','codex'];await render(true);
 assert.equal(document.querySelectorAll('.models-switch [role="tab"]').length,2);
 assert.equal(document.querySelector('[data-client-tab="codex"]').getAttribute('aria-selected'),'true');
 await act(async()=>document.querySelector('[data-client-tab="claude"]').click());
 bridge.modelClients=['codex'];await render(true);await wait(()=>!document.querySelector('#client-panel-codex').hidden,'remaining client panel');
 assert.equal(document.querySelectorAll('.models-switch [role="tab"]').length,0);
 assert.equal(document.querySelector('#models-single-client').textContent,'ChatGPT');
 bridge.modelClients=['claude','codex'];await render(true);
 const codexTab=document.querySelector('[data-client-tab="codex"]');
 assert.equal(codexTab.getAttribute('aria-selected'),'true');
 assert.equal(document.querySelector('#client-panel-codex').getAttribute('role'),'tabpanel');
 assert.equal(document.querySelector('#client-panel-codex').getAttribute('aria-labelledby'),codexTab.id);
 pass('removing the selected client shows the survivor; adding a second restores correctly labelled tabs without changing the survivor');
 bridge.modelClients=[];
 bridge.api.previewConfigurationImport=async()=>({sources:[]});
 bridge.api.importConfigurations=async()=>{throw Error('Opening the empty state must not write configuration');};
 await render(true);
 assert.equal(document.querySelectorAll('.models-switch [role="tab"],#models-single-client').length,0);
 assert.equal(document.querySelector('.models-empty p').textContent,'尚未添加客户端');
 assert.deepEqual([...document.querySelectorAll('.models-empty button')].map(item=>item.textContent),['导入配置','添加客户端']);
 assert.ok(document.querySelector('.models-manage-clients'));
 bridge.modelClients=['codex'];await render(true);await wait(()=>button()&&!button().disabled,'restored model client');
 assert.equal(document.querySelector('.models-empty'),null);
 pass('an empty client list offers import and direct add-client actions and shows the model panel when a client is added');
 await choose('gpt-6.1-sol');await wait(()=>!button().disabled,'saved model');
 assert.equal(writes.at(-1).compatibleModel,'gpt-6.1-sol','subscription selection must not write the new model only to officialModel');
 assert.equal(writes.at(-1).officialModel,'deepseek-v4-pro');assert.ok(button().textContent.includes('gpt-6.1-sol'));
 assert.ok(notices.some(n=>n[3]==='model-trace-prerequisite'&&n[4]?.actionProps?.children==='开启 Trace'));
 await render(false);await render(true);assert.ok(button().textContent.includes('gpt-6.1-sol'));
 pass('subscription selection writes and displays the selected service model while the actual disk route stays official, including page re-entry');
 readHold=deferred();await render(false);await render(true);hold=deferred();await choose('gpt-6-luna');
 assert.ok(button().textContent.includes('gpt-6-luna'));assert.equal(button().disabled,false,'the picker accepts a newer choice while the previous write is pending');
 await act(async()=>readHold.resolve({...saved,compatible:{...saved.compatible,model:'old-read'}}));readHold=null;
 assert.ok(button().textContent.includes('gpt-6-luna'));await act(async()=>hold.resolve());hold=null;await wait(()=>!button().disabled,'write completed');
 pass('pending choice is visible immediately and a stale read cannot overwrite it');
 fail=true;await choose('gpt-6.1-sol');await wait(()=>!button().disabled,'failed write');assert.ok(button().textContent.includes('gpt-6.1-sol'));
 await render(false);await render(true);assert.ok(button().textContent.includes('gpt-6.1-sol'));
 fail=false;await act(async()=>notices.findLast(n=>n[0]==='error')[4].actionProps.onClick());assert.equal(saved.compatible.model,'gpt-6.1-sol');
 pass('write failure retains the exact choice across navigation and provides a working Retry');
 mismatch=true;const before=notices.length;await choose('gpt-6-luna');await wait(()=>!button().disabled,'mismatched save');
 assert.ok(notices.slice(before).some(n=>n[0]==='error'&&n[2].message.includes('回读')));assert.ok(!notices.slice(before).some(n=>n[0]==='toast'));
 await render(false);await render(true);assert.ok(button().textContent.includes('gpt-6-luna'));
 mismatch=false;await act(async()=>notices.findLast(n=>n[0]==='error')[4].actionProps.onClick());assert.equal(saved.compatible.model,'gpt-6-luna');
 pass('a successful RPC returning the wrong model cannot produce a success toast, erase the choice, or prevent retry');
 bridge.runtime={tracingEnabled:true,clients:[]};saved={...saved,mode:'compatible'};await render(false);await render(true);await choose('gpt-6.1-sol');await wait(()=>!button().disabled,'active Trace save');assert.equal(saved.compatible.model,'gpt-6.1-sol');
 assert.ok(closedToasts.includes('model-trace-prerequisite'));
 assert.ok(closedToasts.includes('claude-desktop-needs-trace'));
 pass('the same selection path saves while Trace is active and removes previous Trace prerequisite toasts');
 const liveUpdate=bridge.api.updateCodexConfig;
 bridge.api.updateCodexConfig=async input=>({...await liveUpdate(input),traceRequired:true,warning:'模型选择已保存，需要开启 Trace 后用于客户端请求。'});
 const lateNoticeStart=notices.length;
 await choose('gpt-6-luna');await wait(()=>!button().disabled,'stale prerequisite ignored');
 assert.ok(!notices.slice(lateNoticeStart).some(n=>n[4]?.description?.includes('需要开启 Trace')||n[4]?.actionProps?.children==='开启 Trace'));
 bridge.api.updateCodexConfig=liveUpdate;
 pass('a late prerequisite result cannot ask to enable already active Trace');
 clientWindow=500000;saved={...saved,modelContextWindow:262144};await render(false);await render(true);await wait(()=>button()?.textContent.includes('256K'),'saved explicit window remains');
 await choose('gpt-6.1-sol[500K]');await wait(()=>!button().disabled,'automatic window saved');assert.equal(writes.at(-1).modelContextWindow,null);assert.equal(saved.compatible.model,'gpt-6.1-sol');assert.equal(saved.modelContextWindow,undefined);
 await choose('gpt-6.1-sol[1M]');await wait(()=>!button().disabled,'explicit extended window saved');assert.equal(saved.modelContextWindow,1000000);
 clientWindow=600000;await render(false);await render(true);await wait(()=>button()?.textContent.includes('[1M]'),'explicit extension retained after metadata refresh');
 await choose('gpt-6.1-sol[600K]');await wait(()=>!button().disabled,'refreshed automatic window saved');assert.equal(writes.at(-1).modelContextWindow,null);assert.equal(saved.modelContextWindow,undefined);
 clientWindow=undefined;await render(false);await render(true);await wait(()=>!button().disabled,'ordinary labels restored');
 pass('actual model selector retains the saved 256K choice, clears its override only on selecting the 500K/600K default, preserves explicit 1M across refresh and keeps the canonical model ID');


 const picker=document.querySelector('[data-client-panel="codex"] .provider-choice button');await act(async()=>picker.click());await wait(()=>[...document.querySelectorAll('[role="option"]')].some(e=>e.textContent==='ChatGPT 官方登录'),'official service option');
 await act(async()=>{const option=[...document.querySelectorAll('[role="option"]')].find(e=>e.textContent==='ChatGPT 官方登录');const down=new MouseEvent('pointerdown',{bubbles:true,button:0,buttons:1});Object.defineProperty(down,'pointerType',{value:'mouse'});option.dispatchEvent(down);option.click()});
 await wait(()=>bridge.providers.active.codex==='official-configured','explicit configured official account selected');
 assert.equal(bridge.providers.connections.find(p=>p.id==='official-configured').subscriptionAccountId,'official-chatgpt-fixture');
 pass('official menu channel exists only because this fixture explicitly configured an account');
 bridge.runtime={tracingEnabled:false,clients:[]};
 const nativeOfficial=bridge.providers.connections.find(p=>p.id==='official-configured');nativeOfficial.codexNativeOfficial=true;
 const originalUpdate=bridge.api.updateCodexConfig;
 bridge.api.updateCodexConfig=async input=>{const result=await originalUpdate(input);saved={...result,warning:undefined};return structuredClone(saved);};
 await render(false);await render(true);const nativeNoticeStart=notices.length;
 await choose('gpt-6-luna');await wait(()=>!button().disabled,'native official model save');
 assert.ok(!document.querySelector('#client-panel-codex .model-note-badge'));
 assert.ok(!notices.slice(nativeNoticeStart).some(n=>JSON.stringify(n).includes('需要开启 Trace')));
 assert.ok(notices.slice(nativeNoticeStart).some(n=>n[0]==='toast'&&n[1]==='gpt-6-luna'&&n[4]?.description==='模型选择已保存'));
 await choose('gpt-6.1-sol');await wait(()=>!button().disabled,'restore fixture model');
 bridge.api.updateCodexConfig=originalUpdate;
 pass('backend-verified native official login saves without a Trace toast or model requirement badge');
 nativeOfficial.codexNativeOfficial=false;nativeOfficial.codexNativeAuth=true;
 bridge.api.updateCodexConfig=async input=>{const result=await originalUpdate(input);saved={...result,warning:undefined};return structuredClone(saved);};
 await render(false);await render(true);const helperNoticeStart=notices.length;
 await choose('gpt-6.1-sol');await wait(()=>!button().disabled,'native credential command model save');
 assert.ok(!notices.slice(helperNoticeStart).some(n=>JSON.stringify(n).includes('需要开启 Trace')));
 assert.ok(notices.slice(helperNoticeStart).some(n=>n[0]==='toast'&&n[4]?.description==='模型选择已保存'));
 assert.ok(!document.querySelector('[data-codex-model]')?.textContent.includes('需 Trace'));
 bridge.api.updateCodexConfig=originalUpdate;
 nativeOfficial.codexNativeAuth=false;nativeOfficial.codexNativeOfficial=true;
 pass('a native Responses subscription with backend-verified credential command saves without requiring Trace');
 await render(false);await act(async()=>[...document.querySelectorAll('.official-chatgpt-account button')].find(e=>e.textContent==='使用此账号').click());
 await wait(()=>bridge.providers.active.codex===null,'explicit direct restoration');await render(true);
 saved={...saved,mode:'official',officialModel:'gpt-6.1-sol'};
 await render(false);await render(true);await choose('gpt-6-luna');await wait(()=>!button().disabled,'official save');
 assert.equal(writes.at(-1).expectedProviderId,null);assert.equal(writes.at(-1).officialModel,'gpt-6-luna');assert.equal(saved.compatible.model,'gpt-6.1-sol');assert.ok(button().textContent.includes('gpt-6-luna'));
 pass('explicit official selection updates only the official model and retains the subscription model');
 await act(async()=>document.querySelector('[data-client-panel="codex"] .provider-choice button').click());
 await wait(()=>[...document.querySelectorAll('[role="option"]')].some(e=>e.textContent==='ChatGPT API 授权'),'independent service option');
 await act(async()=>{const option=[...document.querySelectorAll('[role="option"]')].find(e=>e.textContent==='ChatGPT API 授权');const down=new MouseEvent('pointerdown',{bubbles:true,button:0,buttons:1});Object.defineProperty(down,'pointerType',{value:'mouse'});option.dispatchEvent(down);option.click()});
 await wait(()=>bridge.providers.active.codex===providerId,'independent choice before subscription page');
 await render(false);await act(async()=>[...document.querySelectorAll('.official-chatgpt-account button')].find(e=>e.textContent==='使用此账号').click());await wait(()=>bridge.providers.active.codex===null,'subscription page selection completed');await render(true);
 assert.equal(document.querySelector('[data-client-panel="codex"] .provider-choice button').textContent,'选择模型服务');
 pass('subscription page official action uses the same guarded service selection while the model page is hidden');
 const savedConnsBeforeGuide=bridge.providers.connections;
 bridge.providers={...bridge.providers,active:{codex:'unconfigured-key',claude:null},connections:[{id:'unconfigured-key',displayName:'Relay',baseUrl:'https://relay.example/v1',bearerToken:'',adapter:'responses',codexApiFormat:'responses',claudeModels:{}}]};
 const origFetchForGuide=bridge.api.fetchModels;
 bridge.api.fetchModels=async()=>[];
 saved={...saved,mode:'compatible',compatible:{...saved.compatible,model:''}};
 await render(false);await render(true);await wait(()=>document.querySelector('[data-client-panel="codex"] .provider-choice button'),'provider guidance ready');
 await act(async()=>document.querySelector('[data-client-panel="codex"] .provider-choice button').click());
 await wait(()=>document.querySelector('[data-choice-action="add-subscription-account"]'),'provider dropdown footer');
 await act(async()=>document.querySelector('[data-choice-action="add-subscription-account"]').click());
 assert.deepEqual(configOpens.at(-1),{tab:'accounts',platform:null});
 await act(async()=>document.querySelector('[data-client-panel="codex"] .provider-choice button').click());
 await wait(()=>document.querySelector('[data-choice-action="add-api-service"]'),'provider api action');
 await act(async()=>document.querySelector('[data-choice-action="add-api-service"]').click());
 assert.deepEqual(configOpens.at(-1),{tab:'services',platform:null});
 await act(async()=>button().click());
 await wait(()=>document.querySelector('[data-choice-action="configure-provider-key"]'),'missing key footer');
 assert.ok(document.querySelector('.xwx-choice-empty').textContent.includes('当前服务尚未填写密钥'));
 await act(async()=>document.querySelector('[data-choice-action="configure-provider-key"]').click());
 assert.deepEqual(providerOpens.at(-1),{id:'unconfigured-key',stayOnPage:true});
 bridge.providers={...bridge.providers,active:{codex:null,claude:null},connections:savedConnsBeforeGuide};
 bridge.api.fetchModels=origFetchForGuide;
 pass('provider dropdown exposes direct API and official-subscription entry points, and missing-key model dropdown guides straight to key setup');
 await act(async()=>root.render(null));
 const makeProvider=(id,subscriptionAccountId)=>({id,displayName:id,subscriptionAccountId,baseUrl:'https://api.openai.com/v1',adapter:'responses',codexApiFormat:'responses',claudeModels:{}});
 const raceApi={...bridge.api},raceProviders=bridge.providers,raceRuntime=bridge.runtime;
 const raceCatalog=['gpt-6.1-sol','gpt-6-luna'].map(id=>({id,vendor:'OpenAI',protocols:['openai-responses'],clients:['codex'],...(clientWindow&&id==='gpt-6.1-sol'?{contextWindow:1050000,codexContextWindow:clientWindow,capabilitySources:{contextWindow:'models.dev'}}:{})}));
 let selectionReads=[],interceptReads=false;
 bridge.modelClients=['codex'];bridge.runtime={tracingEnabled:true,clients:[]};
 bridge.providers={active:{codex:'race-first',claude:null},connections:['race-first','race-second','race-third'].map(id=>makeProvider(id))};
 saved={...saved,mode:'compatible',compatible:{...saved.compatible,model:'gpt-6.1-sol'}};bridge.codexConfig=saved;
 bridge.api.getCodexConfig=async()=>{if(!interceptReads)return structuredClone(saved);const read=deferred();selectionReads.push(read);return read.promise};
 bridge.api.fetchModels=async()=>raceCatalog;
 async function chooseProvider(label){await act(async()=>document.querySelector('[data-client-panel="codex"] .provider-choice button').click());await wait(()=>[...document.querySelectorAll('[role=option]')].some(item=>item.textContent===label),'provider '+label);await selectOption([...document.querySelectorAll('[role=option]')].find(item=>item.textContent===label));}
 await render(true);await wait(()=>button()&&!button().disabled,'race initial state');
 interceptReads=true;const raceStart=notices.length;
 await chooseProvider('race-second');await wait(()=>selectionReads.length===1,'first provider read pending');
 assert.ok(!notices.slice(raceStart).some(n=>n[1]==='模型服务已切换'),'a pending read is not a verified successful switch');
 // Re-entry starts a newer read immediately after the write, while the
 // original read is still pending.
 await render(false);await render(true);
 await wait(()=>selectionReads.length===2,'newer same-provider read');
 const fresh={...saved,compatible:{...saved.compatible,model:'gpt-6-luna'}};
 await act(async()=>selectionReads[1].resolve(fresh));
 await act(async()=>selectionReads[0].resolve({...saved,compatible:{...saved.compatible,model:'obsolete-model'}}));
 await wait(()=>notices.slice(raceStart).some(n=>n[1]==='模型服务已切换'),'superseded read must not suppress switch success');
 assert.ok(button().textContent.includes('gpt-6-luna'));
 assert.equal(notices.slice(raceStart).filter(n=>n[1]==='模型服务已切换').length,1);
 assert.ok(notices.slice(raceStart).some(n=>n[4]?.description?.includes('模型目录已更新')));
 pass('overlapping same-provider reads preserve the newer model and still notify a committed hot switch once');
 selectionReads=[];const failureStart=notices.length;
 await chooseProvider('race-third');await wait(()=>selectionReads.length===1,'read before genuine failure');
 await render(false);await render(true);
 await wait(()=>selectionReads.length===2,'superseding read before genuine failure');
 await act(async()=>selectionReads[1].reject(Error('isolated config read failed')));
 await act(async()=>selectionReads[0].resolve(saved));
 await wait(()=>notices.slice(failureStart).some(n=>n[1]==='模型配置暂未读取，服务选择保留'),'real failure continuation');
 assert.ok(!notices.slice(failureStart).some(n=>n[1]==='模型服务已切换'));
 assert.equal(bridge.providers.active.codex,'race-third');
 pass('a failed newer read retains the service and actionable retry without a false switch success');
 selectionReads=[];const staleStart=notices.length;
 await chooseProvider('race-first');await wait(()=>selectionReads.length===1,'obsolete provider read');
 await chooseProvider('race-second');await wait(()=>selectionReads.length===2,'latest provider read');
 await act(async()=>selectionReads[1].resolve(fresh));
 await wait(()=>notices.slice(staleStart).some(n=>n[1]==='模型服务已切换'),'latest provider verified');
 await act(async()=>selectionReads[0].resolve({...saved,compatible:{...saved.compatible,model:'obsolete-provider-model'}}));
 assert.equal(bridge.providers.active.codex,'race-second');assert.ok(button().textContent.includes('gpt-6-luna'));
 assert.equal(notices.slice(staleStart).filter(n=>n[1]==='模型服务已切换').length,1);
 pass('a newer provider choice suppresses the previous read and its success notice');
 interceptReads=false;
 bridge.api.switchClientProvider=async({client,providerId:id})=>{bridge.providers={...bridge.providers,active:{...bridge.providers.active,[client]:id}};return bridge.providers};
 bridge.api.getClaudeEnvironmentOverrides=async()=>({overrides:[]});bridge.api.getClaudeModels=async()=>({sonnet:'gpt-6.1-sol'});
 for(const client of ['codex','claude']) {
   await act(async()=>root.render(null));bridge.modelClients=[client];bridge.providers={...bridge.providers,active:{...bridge.providers.active,[client]:'race-first'}};
   let catalogReads=[],interceptCatalog=false;
   const readCatalog=async()=>{if(!interceptCatalog)return raceCatalog;const read=deferred();catalogReads.push(read);return read.promise};
   bridge.api.fetchModels=client==='codex'?readCatalog:async()=>raceCatalog;bridge.api.fetchProviderModels=client==='claude'?readCatalog:async()=>raceCatalog;
   await render(true);await wait(()=>document.querySelector(`[data-client-panel="${client}"] .provider-choice button`),'catalog race initial '+client);
   const change=async label=>{await act(async()=>document.querySelector(`[data-client-panel="${client}"] .provider-choice button`).click());await wait(()=>[...document.querySelectorAll('[role=option]')].some(item=>item.textContent===label),'catalog provider '+label);await selectOption([...document.querySelectorAll('[role=option]')].find(item=>item.textContent===label));};
   const verifyCatalog=async expected=>{const trigger=document.querySelector(client==='codex'?'[data-codex-model] button':'[data-claude-model=sonnet] button');await act(async()=>trigger.click());await wait(()=>[...document.querySelectorAll('[role=option]')].some(item=>item.textContent.includes(expected)),'latest catalog '+expected);assert.ok(![...document.querySelectorAll('[role=option]')].some(item=>item.textContent.includes('obsolete-catalog')));await act(async()=>document.activeElement.dispatchEvent(new window.KeyboardEvent('keydown',{key:'Escape',bubbles:true})));};
   {
     interceptCatalog=true;let start=notices.length;await change('race-second');await wait(()=>catalogReads.length===1,'old catalog '+client);
     await act(async()=>window.dispatchEvent(new Event('xwxdeck:metadata-changed')));
     await wait(()=>catalogReads.length===2,'newer same-provider catalog '+client);
     await act(async()=>catalogReads[1].resolve([{id:'gpt-6-luna',vendor:'OpenAI',protocols:['openai-responses'],clients:['codex','claude']}]));
     await act(async()=>catalogReads[0].resolve([{id:'obsolete-catalog',vendor:'Synthetic'}]));
     await wait(()=>notices.slice(start).some(n=>n[1]==='模型服务已切换'),'superseded catalog success '+client);
     assert.equal(notices.slice(start).filter(n=>n[1]==='模型服务已切换').length,1);assert.ok(!notices.slice(start).some(n=>n[1]==='模型列表未加载'));await verifyCatalog('gpt-6-luna');
     pass(client+' overlapping catalogs preserve the latest list and hot-switch notification');
     catalogReads=[];start=notices.length;await change('race-third');await wait(()=>catalogReads.length===1,'failing old catalog '+client);
     await act(async()=>window.dispatchEvent(new Event('xwxdeck:metadata-changed')));await wait(()=>catalogReads.length===2,'failing newer catalog '+client);
     await act(async()=>catalogReads[1].reject(Error('isolated latest catalog failure')));await act(async()=>catalogReads[0].resolve(raceCatalog));
     await wait(()=>notices.slice(start).some(n=>n[1]==='模型列表未加载'),'catalog failure recovery '+client);assert.ok(!notices.slice(start).some(n=>n[1]==='模型服务已切换'));
     const retry=notices.slice(start).findLast(n=>n[1]==='模型列表未加载')[4].actionProps;assert.equal(retry.children,'重试列表');await act(async()=>retry.onClick());await wait(()=>catalogReads.length===3,'catalog Retry '+client);await act(async()=>catalogReads[2].resolve(raceCatalog));await verifyCatalog('gpt-6.1-sol');
     pass(client+' actual latest-catalog failure offers working Retry and cannot fake switch success');
     catalogReads=[];start=notices.length;const started=Date.now();await change('race-first');await wait(()=>catalogReads.length===1,'budget old catalog '+client);
     await act(async()=>window.dispatchEvent(new Event('xwxdeck:metadata-changed')));await wait(()=>catalogReads.length===2,'budget newer catalog '+client);await act(async()=>catalogReads[0].resolve(raceCatalog));
     await act(async()=>new Promise(resolve=>setTimeout(resolve,2050)));await wait(()=>notices.slice(start).some(n=>n[1]==='模型服务已切换'),'bounded catalog wait '+client);
     assert.ok(Date.now()-started<2900);assert.ok(notices.slice(start).some(n=>n[4]?.description?.includes('列表仍在加载')));await act(async()=>catalogReads[1].resolve(raceCatalog));
     pass(client+' superseding catalogue requests share one foreground budget while remaining usable');
   }
 }
 await act(async()=>root.render(null));Object.assign(bridge.api,raceApi);bridge.providers=raceProviders;bridge.runtime=raceRuntime;
 const registry={active:{codex:'official-second',claude:null},connections:[makeProvider('official-first','official-chatgpt'),makeProvider('official-second','official-chatgpt-second'),makeProvider('api-first','account'),makeProvider('compatible')]};
 const channelWrites=[];
 const renderPicker=value=>act(async()=>root.render(React.createElement(mod.exports.ProviderPicker,{registry,client:'codex',value,onChange:id=>channelWrites.push(id)})));
 async function options(){await act(async()=>document.querySelector('.provider-choice button').click());await wait(()=>document.querySelector('[role="option"]'),'channel menu');return [...document.querySelectorAll('[role="option"]')];}
 async function selectOption(option){await act(async()=>{const down=new MouseEvent('pointerdown',{bubbles:true,button:0,buttons:1});Object.defineProperty(down,'pointerType',{value:'mouse'});option.dispatchEvent(down);option.click()});}
 await renderPicker('official-second');
 assert.ok(document.querySelector('.provider-choice button').textContent.includes('ChatGPT 官方登录'));
 let items=await options();assert.equal(items.filter(e=>e.textContent==='ChatGPT 官方登录').length,1);
 assert.equal(items.filter(e=>e.textContent==='ChatGPT API 授权').length,1);
 assert.ok(!items.some(e=>e.textContent==='ChatGPT 官方账号'));assert.deepEqual(channelWrites,[]);
 await selectOption(items.find(e=>e.textContent==='ChatGPT 官方登录'));assert.ok(channelWrites.every(id=>id==='official-second'));
 await renderPicker(null);assert.equal(document.querySelector('.provider-choice button').textContent,'选择模型服务');items=await options();await selectOption(items.find(e=>e.textContent==='ChatGPT 官方登录'));assert.equal(channelWrites.at(-1),'official-second');
 await renderPicker('compatible');items=await options();await selectOption(items.find(e=>e.textContent==='ChatGPT 官方登录'));assert.equal(channelWrites.at(-1),'official-second');
 await renderPicker('official-second');await renderPicker('compatible');items=await options();await selectOption(items.find(e=>e.textContent==='ChatGPT 官方登录'));assert.equal(channelWrites.at(-1),'official-second');
 await renderPicker('official-first');
 registry.connections = registry.connections.filter(provider => provider.id !== 'official-first');
 await renderPicker('compatible');
 items=await options();await selectOption(items.find(e=>e.textContent==='ChatGPT 官方登录'));assert.equal(channelWrites.at(-1),'official-second');
 pass('one official channel keeps API separate and keeps each explicitly configured pool account selected and never synthesizes a default direct-login item');
 await act(async()=>root.render(null));
 const providerRetryWrites=[];
 const switchBeforeRetry=bridge.api.switchClientProvider;
 bridge.providers={active:{codex:'relay-test',claude:null},connections:[makeProvider('relay-test'),makeProvider('official-live','official-chatgpt-live')]};
 bridge.api.switchClientProvider=async input=>{
   providerRetryWrites.push(input);
   if(providerRetryWrites.length===1)throw Error('fixture config write failed');
   return switchBeforeRetry(input);
 };
 await render(true);
 const providerRetryStart=notices.length;
 const providerConfirmStart=globalThis.__codexModelFixture.confirmations.length;
 await chooseProvider('ChatGPT 官方登录');
 await wait(()=>notices.slice(providerRetryStart).some(n=>n[1]==='目标服务未完全写入，选择已保留'),'initial switch write error');
 const retrySwitch=notices.slice(providerRetryStart).find(n=>n[1]==='目标服务未完全写入，选择已保留');
 assert.equal(retrySwitch[2].message,'fixture config write failed');
 assert.equal(retrySwitch[4].actionProps.children,'重试并修复');
 await act(async()=>retrySwitch[4].actionProps.onClick());
 await wait(()=>bridge.providers.active.codex==='official-live','retry wrote exact official connection');
 assert.deepEqual(providerRetryWrites,Array(2).fill({client:'codex',providerId:'official-live'}));
 assert.equal(globalThis.__codexModelFixture.confirmations.length,providerConfirmStart);
 pass('a switch write error keeps its actual cause and directly reapplies the chosen official subscription without confirmation');

 const connections = [...bridge.providers.connections, makeProvider('new-source','official-chatgpt-new')];
 bridge.providers = {...bridge.providers, active: {...bridge.providers.active, codex:'new-source'}, connections};
 await render(true);
 const providerLabel = () => document.querySelector('#client-panel-codex .provider-choice button').textContent;
 assert.equal(providerLabel(),'ChatGPT 官方登录');
 await chooseProvider('relay-test');
 await wait(()=>bridge.providers.active.codex==='relay-test','Relay fixture selected');
 bridge.api.switchClientProvider=async input=>{providerRetryWrites.push(input);throw Error('second write failed');};
 const secondAttempt = notices.length;
 await chooseProvider('ChatGPT 官方登录');
 await wait(()=>notices.slice(secondAttempt).some(n=>n[1]==='目标服务未完全写入，选择已保留'),'second switch error');
 const obsoleteRetry = notices.slice(secondAttempt).find(n=>n[1]==='目标服务未完全写入，选择已保留')[4].actionProps;
 assert.equal(providerRetryWrites.at(-1).providerId,'new-source');
 const attempts = providerRetryWrites.length;
 bridge.providers={...bridge.providers,active:{...bridge.providers.active,codex:null}};
 await render(true);
 assert.equal(providerLabel(),'选择模型服务');
 await act(async()=>obsoleteRetry.onClick());
 assert.equal(providerRetryWrites.length,attempts);

 const oldWrite = deferred();
 bridge.api.switchClientProvider=async input=>{providerRetryWrites.push(input);return oldWrite.promise;};
 await chooseProvider('relay-test');
 const lateResult = {...bridge.providers, active:{...bridge.providers.active,codex:'relay-test'}};
 bridge.providers={...bridge.providers,active:{...bridge.providers.active,codex:'new-source'}};
 await render(true);
 const beforeLateResult = notices.length;
 await act(async()=>oldWrite.resolve(lateResult));
 assert.equal(providerLabel(),'ChatGPT 官方登录');
 assert.equal(bridge.providers.active.codex,'new-source');
 assert.ok(!notices.slice(beforeLateResult).some(notice=>notice[1]==='模型服务已切换'));
 pass('a separately saved provider reaches the model selector and neither an old Retry nor a late switch response restores the previous choice');
 Object.assign(bridge.api,raceApi);bridge.providers=raceProviders;
 await act(async()=>root.render(null));
 const originalRead=bridge.api.getOfficialChatgptAccount;
 const quotaAccount={id:'official-chatgpt',label:'Cache account',accountKey:'first',status:'connected',quotaDetails:{windows:[{limitId:'codex',window:'primary',remainingPercent:77,windowSeconds:18000,resetsAt:2000000000}]}};
 let localAccount=structuredClone(quotaAccount),remoteAccount=structuredClone(quotaAccount),localWait=null,remoteWait=null,remoteFailure=false;
 bridge.api.getOfficialChatgptAccount=async input=>{if(input?.refresh===false){if(localWait)await localWait.promise;return structuredClone(localAccount)}if(remoteWait)await remoteWait.promise;if(remoteFailure)throw Error('network unavailable');return structuredClone(remoteAccount)};
 const renderAccount=()=>act(async()=>root.render(React.createElement(mod.exports.OfficialChatgptAccount,{active:true})));
 const meters=()=>document.querySelectorAll('[role="meter"]');
 await renderAccount();await wait(()=>meters().length===1&&!document.querySelector('button[aria-label="刷新额度"]').disabled,'initial allowance');
 localWait=deferred();remoteWait=deferred();
 await act(async()=>window.dispatchEvent(new Event('focus')));assert.equal(meters().length,1);
 await act(async()=>localWait.resolve());localWait=null;assert.equal(meters().length,1);
 await act(async()=>remoteWait.resolve());remoteWait=null;await wait(()=>!document.querySelector('button[aria-label="刷新额度"]').disabled,'refresh finished');
 await act(async()=>root.render(null));localWait=deferred();await renderAccount();assert.equal(meters().length,1);
 remoteFailure=true;await act(async()=>localWait.resolve());localWait=null;await wait(()=>document.body.textContent.includes('network unavailable'),'cached failure');assert.equal(meters().length,1);
 remoteWait=deferred();localAccount=structuredClone(quotaAccount);remoteFailure=true;
 await act(async()=>document.querySelector('button[aria-label="刷新额度"]').click());assert.equal(meters().length,1);
 localAccount={id:'official-chatgpt',label:'Changed during read',accountKey:'second',status:'connected'};
 await act(async()=>remoteWait.resolve());remoteWait=null;await wait(()=>!document.querySelector('button[aria-label="刷新额度"]').disabled,'changed login failure');
 assert.equal(meters().length,0);assert.ok(document.body.textContent.includes('Changed during read'));
 localAccount=structuredClone(quotaAccount);
 remoteFailure=false;remoteAccount={...quotaAccount,quotaDetails:{windows:[]}};
 await act(async()=>document.querySelector('button[aria-label="刷新额度"]').click());assert.equal(meters().length,0);
 localAccount={id:'official-chatgpt',label:'Another account',accountKey:'second',status:'connected'};remoteAccount=localAccount;
 await act(async()=>document.querySelector('button[aria-label="刷新额度"]').click());assert.equal(meters().length,0);assert.ok(document.body.textContent.includes('Another account'));
 localAccount={...localAccount,status:'signed-out'};
 await act(async()=>document.querySelector('button[aria-label="刷新额度"]').click());assert.equal(meters().length,0);assert.ok(document.body.textContent.includes('已退出'));
 assert.ok([...document.querySelectorAll('.official-chatgpt-error-row button')].some(btn=>btn.textContent==='重新登录'),'signed-out official account exposes re-login button');
 localAccount={...quotaAccount,quotaDetails:{windows:[],httpStatus:401},quotaError:'官方登录暂时未通过验证（HTTP 401），请在 ChatGPT 中确认登录后刷新'};
 remoteAccount=localAccount;
 await act(async()=>document.querySelector('button[aria-label="刷新额度"]').click());
 await wait(()=>document.body.textContent.includes('HTTP 401'),'401 official error');
 assert.ok([...document.querySelectorAll('.official-chatgpt-error-row button')].some(btn=>btn.textContent==='重新登录'),'401 official account exposes re-login button');
 bridge.api.getOfficialChatgptAccount=originalRead;
 pass('model quota survives focus refresh, slow local read and full remount; network failure keeps validated cache, authoritative empty/identity change/logout and identity changes during a failed network read remove old bars');
 await act(async()=>root.render(null));
 const lifecycleModels=[{id:'retired-fixture',vendor:'Service',lifecycleStatus:'Shutdown',protocols:['chat-completions'],clients:['codex']},{id:'retiring-fixture',vendor:'Service',lifecycleStatus:'Retiring',protocols:['chat-completions'],clients:['codex']},{id:'unknown-status-fixture',vendor:'Service',protocols:['chat-completions'],clients:['codex']}];
 let selected='';
 await act(async()=>root.render(React.createElement(mod.exports.ModelPicker,{value:'retired-fixture',catalog:lifecycleModels,onChange:id=>selected=id})));
 const lifecycleButton=()=>document.querySelector('.xwx-combobox button');
 assert.ok(lifecycleButton().textContent.includes('retired-fixture'));assert.ok(lifecycleButton().textContent.includes('已下线'));
 await act(async()=>lifecycleButton().click());
 await wait(()=>document.querySelectorAll('[role="option"]').length===2,'available lifecycle options');
 assert.ok(![...document.querySelectorAll('[role="option"]')].some(e=>e.textContent.includes('retired-fixture')));
 assert.ok([...document.querySelectorAll('[role="option"]')].some(e=>e.textContent.includes('unknown-status-fixture')));
 await act(async()=>{const option=[...document.querySelectorAll('[role="option"]')].find(e=>e.textContent.includes('retiring-fixture'));const down=new MouseEvent('pointerdown',{bubbles:true,button:0,buttons:1});Object.defineProperty(down,'pointerType',{value:'mouse'});option.dispatchEvent(down);option.click()});
 assert.equal(selected,'retiring-fixture');
 pass('actual Base UI menu hides Shutdown including the saved value, preserves its trigger/status and allows Retiring or unknown models');
 await act(async()=>root.render(null));
 const purposeModels=[...lifecycleModels,{id:'alias-embedding',vendor:'Service',taskTypes:['TextEmbedding']},{id:'alias-video',vendor:'Service',outputModalities:['video']},{id:'gpt-image-2',vendor:'Service'},{id:'vision-chat',vendor:'Service',inputModalities:['image','text'],outputModalities:['text']}];
 await act(async()=>root.render(React.createElement(mod.exports.ModelPicker,{value:'alias-embedding',catalog:purposeModels,onChange:id=>selected=id})));
 assert.ok(lifecycleButton().textContent.includes('alias-embedding'));
 await act(async()=>lifecycleButton().click());
 await wait(()=>document.querySelectorAll('[role="option"]').length===3,'conversational options only');
 const purposeOptions=[...document.querySelectorAll('[role="option"]')].map(e=>e.textContent);
 for(const id of ['alias-embedding','alias-video','gpt-image-2'])assert.ok(!purposeOptions.some(s=>s.includes(id)));
 assert.ok(purposeOptions.some(s=>s.includes('vision-chat')));
 await act(async()=>{const option=[...document.querySelectorAll('[role="option"]')].find(e=>e.textContent.includes('vision-chat'));const down=new MouseEvent('pointerdown',{bubbles:true,button:0,buttons:1});Object.defineProperty(down,'pointerType',{value:'mouse'});option.dispatchEvent(down);option.click()});
 assert.equal(selected,'vision-chat');
 pass('actual model picker excludes image/video/embedding including a saved alias, while keeping image-input text-output chat selectable');
 await act(async()=>root.render(null));
 const vendorModels=[
  {id:'glm-5.3',vendor:'智谱',protocols:['chat-completions'],clients:['codex']},
  {id:'doubao-seed-2-0-pro',vendor:'豆包',protocols:['chat-completions'],clients:['codex']},
  {id:'gui-plus',vendor:'千问',protocols:['chat-completions'],clients:['codex']},
  {id:'claude-opus-5-5',vendor:'Anthropic',protocols:['anthropic-messages'],clients:['codex']},
  {id:'gemini-3.5-flash',vendor:'Google',protocols:['gemini'],clients:['codex']},
  {id:'gpt-6.3-astra',vendor:'OpenAI',protocols:['openai-responses'],clients:['codex']},
  {id:'mimo-v2.5-pro',vendor:'小米',protocols:['chat-completions'],clients:['codex']},
 ];
 await act(async()=>root.render(React.createElement(mod.exports.ModelPicker,{value:'claude-opus-5-5',catalog:vendorModels,onChange:id=>selected=id})));
 await act(async()=>lifecycleButton().click());
 await wait(()=>document.querySelectorAll('[role="option"]').length===vendorModels.length,'vendor sorted options');
 assert.deepEqual(
  [...document.querySelectorAll('[role="option"]')].map(e=>e.getAttribute('data-model-id')),
  ['claude-opus-5-5','gemini-3.5-flash','gpt-6.3-astra','gui-plus','doubao-seed-2-0-pro','glm-5.3','mimo-v2.5-pro'],
 );
 assert.equal(document.querySelector('.model-spec-vendor')?.textContent,'Anthropic');
 await act(async()=>root.render(null));
 await act(async()=>root.render(React.createElement(mod.exports.ModelPicker,{
  value:'custom-preview',
  catalog:[{id:'custom-preview',vendor:'',protocols:['openai-responses'],clients:['codex']}],
  fallbackVendor:'ChatGPT 官方登录',
  onChange:id=>selected=id,
 })));
 await act(async()=>lifecycleButton().click());
 await wait(()=>document.querySelector('.model-spec-vendor')?.textContent==='ChatGPT 官方登录','fallback vendor from selected provider');
 pass('model picker sorts real model vendors in VENDOR_ORDER, displays real vendor in the companion spec card and falls back to the selected provider label');
 await act(async()=>root.render(null));
 let catalogFails=false;
 bridge.api.fetchProviderModels=async()=>{if(catalogFails)throw Error('HTTP 503');return purposeModels};
 await act(async()=>root.render(React.createElement(mod.exports.ProviderConnectionChecks,{provider:{...bridge.providers.connections[0],codexModel:'alias-embedding',claudeModels:{}},disabled:false,draftChanged:false})));
 await wait(()=>document.querySelectorAll('.provider-model-row').length===3,'provider model rows');
 assert.ok(!document.querySelector('.provider-models-list').textContent.includes('retired-fixture'));
 for(const id of ['alias-embedding','alias-video','gpt-image-2'])assert.ok(!document.querySelector('.provider-models-list').textContent.includes(id));
 catalogFails=true;await act(async()=>document.querySelector('#provider-read-models').click());
 await wait(()=>document.querySelector('.provider-models-notice')?.textContent.includes('5xx'),'refresh failure notice');
 assert.equal(document.querySelectorAll('.provider-model-row').length,3);
 pass('provider test list also omits a saved Shutdown model; failed refresh displays the error and retains the last available rows');
 await act(async()=>root.render(null));
 let authSnapshot={preserveOfficialLogin:false,unifySessionHistory:false,authMode:'chatgpt'};
 const authOperations=[];
 bridge.codexEnhancements=authSnapshot;
 bridge.runtime={tracingEnabled:false,traceWarningGB:8,traceDetailLimitGB:8,traceUsageOnly:false,clients:[]};
 bridge.api.getCodexEnhancements=async()=>authSnapshot;
 bridge.api.updateCodexEnhancements=async patch=>{authOperations.push(['auth',patch]);authSnapshot={...authSnapshot,...patch};return authSnapshot;};
 bridge.api.getState=async()=>structuredClone(bridge.runtime);
 bridge.api.setTraceStoragePolicy=async policy=>{authOperations.push(['storage',policy]);return {...bridge.runtime,traceUsageOnly:policy.usageOnly};};
 bridge.api.toggleTracing=async enabled=>{authOperations.push(['trace',enabled]);return {...bridge.runtime,tracingEnabled:enabled};};
 bridge.patch=patch=>Object.assign(bridge,patch);
 await render(true);await wait(()=>globalThis.__codexModelFixture.enhancementsProps,'enhancement actions');
 await act(async()=>globalThis.__codexModelFixture.enhancementsProps.onUpdate({preserveOfficialLogin:true,traceUsageOnly:true}));
 assert.deepEqual(authOperations,[['auth',{preserveOfficialLogin:true}],['storage',{usageOnly:true}],['trace',true]]);
 assert.equal(bridge.runtime.traceWarningGB,8);assert.equal(bridge.runtime.traceUsageOnly,true);assert.equal(bridge.runtime.tracingEnabled,true);
 authOperations.length=0;
 await act(async()=>globalThis.__codexModelFixture.enhancementsProps.onUpdate({preserveOfficialLogin:true,traceUsageOnly:false}));
 assert.deepEqual(authOperations,[['auth',{preserveOfficialLogin:true}],['storage',{usageOnly:false}]]);
 assert.equal(bridge.runtime.traceWarningGB,8);
 pass('official login changes only future recording before starting Trace; capacity remains unchanged and an active proxy is reused');

 // Trace client-disabled guidance & one-click enablement across provider switch, model pick and official login.
 authOperations.length=0;
 bridge.runtime={tracingEnabled:false,traceWarningGB:8,traceDetailLimitGB:8,traceUsageOnly:false,clients:[{id:'codex-cli',label:'ChatGPT',enabled:false,status:'off',statusText:'已暂停',detail:''}]};
 bridge.api.toggleClient=async id=>{authOperations.push(['client',id]);bridge.runtime={...bridge.runtime,clients:bridge.runtime.clients.map(c=>c.id===id?{...c,enabled:true,status:'idle'}:c)};return structuredClone(bridge.runtime);};
 await render(true);await wait(()=>globalThis.__codexModelFixture.enhancementsProps,'disabled-client enhancements');
 await act(async()=>globalThis.__codexModelFixture.enhancementsProps.onUpdate({preserveOfficialLogin:true,traceUsageOnly:false}));
 assert.deepEqual(authOperations,[['auth',{preserveOfficialLogin:true}],['client','codex-cli'],['trace',true]]);
 pass('enabling preserveOfficialLogin also turns on a disabled ChatGPT client before starting Trace');

 const disabledProvider=makeProvider('relay-disabled');
 disabledProvider.displayName='Relay';
 disabledProvider.codexModel='gpt-6.1-sol';
 disabledProvider.clientRoutes={codex:{traceRequired:true,reason:'preserve-official-login',directSupported:true,model:'gpt-6.1-sol',wire:'responses'}};
 bridge.providers={active:{codex:null,claude:null},connections:[disabledProvider]};
 bridge.api.getProviders=async()=>structuredClone(bridge.providers);
 bridge.api.switchClientProvider=async({client,providerId:id})=>{bridge.providers={...bridge.providers,active:{...bridge.providers.active,[client]:id}};return {...structuredClone(bridge.providers),traceRequired:true,traceRequirementReason:'preserve-official-login',directSupported:true,model:'gpt-6.1-sol',wire:'responses',tracePrerequisiteWarning:!bridge.runtime.tracingEnabled};};
 bridge.api.updateCodexConfig=async input=>{writes.push(input);saved={...saved,mode:'compatible',compatible:{...saved.compatible,model:input.compatibleModel},traceRequired:true,traceRequirementReason:'preserve-official-login',directSupported:true,model:input.compatibleModel,wire:'responses',tracePrerequisiteWarning:!bridge.runtime.tracingEnabled};return structuredClone(saved);};
 bridge.api.getCodexConfig=async()=>structuredClone(saved);
 bridge.api.fetchModels=async()=>['gpt-6.1-sol','gpt-6-luna'].map(id=>({id,vendor:'OpenAI',protocols:['openai-responses'],clients:['codex']}));
 // Case 1: Trace OFF + ChatGPT OFF in Trace
 bridge.runtime={tracingEnabled:false,clients:[{id:'codex-cli',label:'ChatGPT',enabled:false,status:'off',statusText:'已暂停',detail:''}]};
 await render(false);await render(true);await wait(()=>document.querySelector('[data-client-panel="codex"] .provider-choice button'),'disabled codex trace off');
 const offDisabledStart=notices.length,offActionsStart=noticeActionClients.length;
 await chooseProvider('Relay');await wait(()=>notices.slice(offDisabledStart).some(n=>n[1]==='服务已保存，开启 Trace 并接入 ChatGPT 后可用'),'trace-off client-off provider notice');
 const offProviderNotice=notices.slice(offDisabledStart).findLast(n=>n[0]==='toast');
 assert.equal(offProviderNotice[4]?.actionProps?.children,'开启并接入');
 offProviderNotice[4].actionProps.onClick();
 assert.deepEqual(noticeActionClients.slice(offActionsStart),[{action:'start-trace',clientId:'codex-cli'}]);
 const offModelStart=notices.length;
 await choose('gpt-6-luna');await wait(()=>notices.slice(offModelStart).some(n=>n[1]==='模型已保存，开启 Trace 并接入 ChatGPT 后可用'),'trace-off client-off model notice');
 assert.equal(notices.slice(offModelStart).findLast(n=>n[0]==='toast')[4]?.actionProps?.children,'开启并接入');
 // Case 2: Trace ON + ChatGPT OFF in Trace (no false green success, toast is NOT auto-dismissed until ChatGPT turns ON)
 bridge.providers={...bridge.providers,active:{codex:null,claude:null}};
 closedToasts.length=0;
 bridge.runtime={tracingEnabled:true,clients:[{id:'codex-cli',label:'ChatGPT',enabled:false,status:'off',statusText:'已暂停',detail:''}]};
 await render(false);await render(true);await wait(()=>document.querySelector('[data-client-panel="codex"] .provider-choice button'),'disabled codex trace on');
 assert.ok(!closedToasts.includes('model-trace-prerequisite'),'starting Trace without enabling ChatGPT must not dismiss ChatGPT prerequisite toast');
 const onDisabledStart=notices.length,onActionsStart=noticeActionClients.length;
 await chooseProvider('Relay');await wait(()=>notices.slice(onDisabledStart).some(n=>n[1]==='服务已保存，在 Trace 中开启 ChatGPT 后可用'),'trace-on client-off provider notice');
 assert.ok(!notices.slice(onDisabledStart).some(n=>n[1]==='模型服务已切换'),'must not show false success when ChatGPT is disabled in Trace');
 const onProviderNotice=notices.slice(onDisabledStart).findLast(n=>n[0]==='toast');
 assert.equal(onProviderNotice[4]?.actionProps?.children,'开启 ChatGPT');
 onProviderNotice[4].actionProps.onClick();
 assert.deepEqual(noticeActionClients.slice(onActionsStart),[{action:'start-trace',clientId:'codex-cli'}]);
 const onModelStart=notices.length;
 await choose('gpt-6.1-sol');await wait(()=>notices.slice(onModelStart).some(n=>n[1]==='模型已保存，在 Trace 中开启 ChatGPT 后可用'),'trace-on client-off model notice');
 assert.equal(notices.slice(onModelStart).findLast(n=>n[0]==='toast')[4]?.actionProps?.children,'开启 ChatGPT');
 bridge.runtime={tracingEnabled:true,clients:[{id:'codex-cli',label:'ChatGPT',enabled:true,status:'taken',statusText:'追踪中',detail:''}]};
 await render(true);
 assert.ok(closedToasts.includes('model-trace-prerequisite'),'enabling ChatGPT in Trace automatically closes the prerequisite toast');
 pass('disabled ChatGPT switch in Trace warns clearly across Trace off/on states, offers one-click client enablement and closes only after ChatGPT is enabled');

 await act(async()=>root.render(null));
 const authWrites=[];let authFails=false;
 const renderAuth=usageOnly=>act(async()=>root.render(React.createElement(mod.exports.ConfirmDialogProvider,null,
   React.createElement(mod.exports.OfficialLoginEnhancements,{enhancements:{...authSnapshot,preserveOfficialLogin:false},usageOnly,
     onUpdate:async patch=>{authWrites.push(patch);if(authFails)throw Error('fixture Trace start failed');return {...authSnapshot,...patch};}}))));
 const authToggle=()=>document.getElementById('codexAuthToggle');
 const authDialog=()=>document.querySelector('[role="alertdialog"]');
 const dialogAction=label=>[...authDialog().querySelectorAll('button')].find(button=>button.textContent===label);
 await renderAuth(false);await act(async()=>authToggle().click());await wait(authDialog,'official login confirmation');
 assert.ok(authDialog().textContent.includes('Token 用量与费用'));
 assert.ok(!authDialog().textContent.includes('永久删除已有 Trace 详细记录'));assert.equal(authDialog().querySelectorAll('input[type="checkbox"]').length,1);
 assert.ok(authDialog().textContent.includes('所有 Trace 请求'));
 assert.equal(authDialog().querySelector('input[type="checkbox"]').checked,false);
 await act(async()=>dialogAction('取消').click());await wait(()=>!authDialog(),'cancel closes confirmation');
 assert.deepEqual(authWrites,[]);
 await act(async()=>authToggle().click());await wait(authDialog,'usage choice confirmation');
 await act(async()=>authDialog().querySelector('input[type="checkbox"]').click());
 assert.equal(authDialog().querySelectorAll('input[type="checkbox"]').length,2);assert.equal(authDialog().querySelectorAll('input[type="checkbox"]')[1].checked,false);
 assert.ok(!authDialog().textContent.includes('删除后无法恢复'));
 await act(async()=>dialogAction('开启并应用').click());await wait(()=>!authDialog(),'usage choice saved');
 assert.deepEqual(authWrites.at(-1),{preserveOfficialLogin:true,traceUsageOnly:true,clearTraceDetails:false});
 pass('actual confirmation explains accounting and global scope without a permanent-deletion paragraph; cancel writes nothing and usage-only leaves deletion off');

 await renderAuth(true);await act(async()=>authToggle().click());await wait(authDialog,'existing usage mode');
 assert.equal(authDialog().querySelector('input[type="checkbox"]').checked,true);
 await act(async()=>authDialog().querySelector('input[type="checkbox"]').click());
 authFails=true;
 await act(async()=>dialogAction('开启并应用').click());await wait(()=>!authDialog(),'failed setup closes confirmed dialog');
 assert.deepEqual(authWrites.at(-1),{preserveOfficialLogin:true,traceUsageOnly:false,clearTraceDetails:false});
 const retry=notices.findLast(notice=>notice[0]==='error'&&notice[1]==='官方登录设置未完全完成')?.[4]?.actionProps?.onClick;
 assert.ok(retry);
 authFails=false;await act(async()=>retry());
 assert.deepEqual(authWrites.at(-1),{preserveOfficialLogin:true,traceUsageOnly:false,clearTraceDetails:false});
 assert.equal(authDialog(),null);
 pass('confirmation preserves the current usage preference; failed application retries the exact confirmed choice without reversing login intent or asking again');
 await renderAuth(true);await act(async()=>authToggle().click());await wait(authDialog,'optional detail cleanup');
 const secondary=()=>authDialog().querySelectorAll('input[type="checkbox"]')[1];
 assert.equal(secondary().checked,false);
 await act(async()=>secondary().click());
 assert.ok(authDialog().textContent.includes('删除后无法恢复'));
 assert.ok(dialogAction('删除并应用'));
 await act(async()=>authDialog().querySelector('input[type="checkbox"]').click());
 assert.equal(authDialog().querySelectorAll('input[type="checkbox"]').length,1);
 assert.ok(!authDialog().textContent.includes('删除后无法恢复'));
 await act(async()=>authDialog().querySelector('input[type="checkbox"]').click());
 assert.equal(secondary().checked,false);
 await act(async()=>secondary().click());
 await act(async()=>dialogAction('删除并应用').click());await wait(()=>!authDialog(),'explicit cleanup saved');
 assert.deepEqual(authWrites.at(-1),{preserveOfficialLogin:true,traceUsageOnly:true,clearTraceDetails:true});
 pass('detail deletion appears only beneath usage-only, starts unchecked, resets when the parent is unchecked, and requires its warning and explicit delete action');
 await act(async()=>root.render(null));
 const historyWrites=[];
 await act(async()=>root.render(React.createElement(mod.exports.ConfirmDialogProvider,null,
   React.createElement(mod.exports.OfficialLoginEnhancements,{enhancements:{...authSnapshot,unifySessionHistory:true},
     onUpdate:async patch=>{historyWrites.push(patch);return {...authSnapshot,...patch,
       ...(historyWrites.length===1?{historyError:'fixture file access denied'}:{})};}}))));
 await act(async()=>document.getElementById('codexHistoryToggle').click());await wait(authDialog,'history restoration confirmation');
 await act(async()=>dialogAction('关闭').click());await wait(()=>!authDialog(),'history confirmation closes');
 const retryHistory=notices.findLast(notice=>notice[0]==='error'&&notice[3]==='codex-history');
 assert.match(retryHistory[2].message,/fixture file access denied/);
 await act(async()=>retryHistory[4].actionProps.onClick());
 assert.deepEqual(historyWrites,Array(2).fill({unifySessionHistory:false,migrateExisting:false,restoreExisting:true}));
 assert.equal(authDialog(),null);
 pass('history restore shows the actual failure and retries the confirmed choice without reopening confirmation');
 console.log(JSON.stringify({passed:true,checks,scope:'Actual React ModelsPage, confirmation dialog and Base UI ModelPicker with native-shaped synthetic bridge snapshots; backend and live account checks separate'}));
}finally{await act(async()=>root.unmount());dom.window.close();delete globalThis.__codexModelFixture;}
