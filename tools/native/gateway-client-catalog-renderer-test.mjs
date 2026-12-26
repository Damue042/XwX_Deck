// Actual panel and model/provider picker logic; synthetic bridge and select DOM atom.
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {resolve} from 'node:path';
import esbuild from 'esbuild';
import {JSDOM} from 'jsdom';
const base=resolve(process.argv[2]??resolve(import.meta.dirname,'../..'));
const dom=new JSDOM('<!doctype html><div id="root"></div>',{url:'https://deck.test/'});
for(const name of ['window','document','navigator','HTMLElement','HTMLInputElement','HTMLButtonElement','HTMLSelectElement','Element','Node','DocumentFragment','ShadowRoot','MutationObserver','Event','CustomEvent','MouseEvent','localStorage'])Object.defineProperty(globalThis,name,{configurable:true,value:name==='window'?dom.window:dom.window[name]});
globalThis.IS_REACT_ACT_ENVIRONMENT=true;
globalThis.getComputedStyle=dom.window.getComputedStyle.bind(dom.window);
globalThis.requestAnimationFrame=dom.window.requestAnimationFrame=cb=>setTimeout(()=>cb(performance.now()),0);
globalThis.cancelAnimationFrame=dom.window.cancelAnimationFrame=clearTimeout;
globalThis.ResizeObserver=dom.window.ResizeObserver=class{observe(){} unobserve(){} disconnect(){}};
dom.window.HTMLElement.prototype.scrollIntoView=()=>{};
globalThis.PointerEvent=dom.window.PointerEvent=dom.window.MouseEvent;
dom.window.matchMedia=()=>({matches:false,addEventListener(){},removeEventListener(){}});
const requireTarget=createRequire(resolve(base,'package.json'));
const React=requireTarget('react'),{act}=React,{createRoot}=requireTarget('react-dom/client');
const result=await esbuild.build({stdin:{contents:"export {GatewayClientModels} from './src/renderer/features/models/GatewayClientModels';",resolveDir:base},bundle:true,platform:'node',format:'cjs',write:false,alias:{'@':resolve(base,'src/renderer')},external:['react','react/*','react-dom','react-dom/*'],plugins:[{name:'synthetic-boundary',setup(build){
 build.onResolve({filter:/^@\/(bridge\/store|lib\/i18n|lib\/toast|components\/ui\/(confirm-dialog|choice-select))$/},args=>({path:args.path,namespace:'fixture'}));
 build.onLoad({filter:/.*/,namespace:'fixture'},args=>({contents:args.path.endsWith('i18n')?'export const t=(s,...args)=>s.replace(/\\{(\\d+)\\}/g,(_,n)=>args[n]??_);export const useLanguage=()=>{};export const getLanguage=()=>"zh-CN";':args.path.endsWith('store')?'export const useBridge=()=>globalThis.__gatewayCatalogFixture.bridge;':args.path.endsWith('confirm-dialog')?'export const useConfirm=()=>async()=>true;':args.path.endsWith('choice-select')?`import React from 'react';const text=v=>v==null?'':typeof v==='string'||typeof v==='number'?String(v):Array.isArray(v)?v.map(text).join(''):text(v.props?.children);export const ChoiceSelect=({label,items,value,onChange,disabled})=>React.createElement('select',{'aria-label':label,value:value??'',disabled,onChange:e=>onChange(e.target.value)},React.createElement('option',{value:''},''),...items.map(item=>React.createElement('option',{key:item.id,value:item.id},text(item.label))));`:'export const showToast=(...v)=>globalThis.__gatewayCatalogFixture.notices.push(["success",...v]);export const closeToast=()=>{};export const showErrorToast=(...v)=>globalThis.__gatewayCatalogFixture.notices.push(["error",...v]);export const openConfiguration=()=>{};export const openProviderSettings=()=>{};'}));
 }}]});
const mod={exports:{}};new Function('require','module','exports',result.outputFiles[0].text)(requireTarget,mod,mod.exports);
const {GatewayClientModels}=mod.exports;
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b});return{promise,resolve,reject}};
const row=(id,extra={})=>({id,vendor:'Other',protocols:['chat-completions'],...extra});
const stale=[row('a-cached')];
const full=[row('a-cached'),row('a-gpt',{protocols:['openai-responses']}),row('a-claude',{protocols:['anthropic-messages']}),row('a-gemini',{protocols:['gemini']}),row('a-retired',{lifecycleStatus:'retired'}),row('text-embedding-fixture',{purpose:'embedding'})];
const results=[];
let root;
const modelTrigger=()=>document.querySelector('button[aria-label="选择模型"]');
const modelValue=()=>modelTrigger()?.closest('.xwx-combobox')?.dataset.value??'';
const optionEls=()=>[...document.querySelectorAll('.model-picker-list [role="option"][data-model-id]')];
const ensureOpen=async()=>{if(!document.querySelector('.model-picker-list')){await act(async()=>{modelTrigger().click();});await flush();}};
const ids=()=>optionEls().map(o=>o.dataset.modelId).filter(Boolean).sort();
const flush=async()=>act(async()=>{await new Promise(r=>setTimeout(r,5))});
async function wait(check,label){for(let n=0;n<60;n++){await flush();if(check())return;}throw Error(label);}
async function render(f){await act(async()=>root.render(React.createElement(GatewayClientModels,{client:'vscode',active:true})));}
function fixture(fetch){const f={requests:[],notices:[],writes:[],saved:{client:'vscode',providerId:'a',model:'manual-choice',automatic:true,configDigest:'synthetic'},bridge:{runtime:{tracingEnabled:false},providers:{connections:['a','b'].map(id=>({id,displayName:id,adapter:'chat-completions',codexApiFormat:'chat-completions',baseUrl:'https://synthetic.invalid/v1',claudeModels:{}})),active:{codex:null,claude:null}},patch(){}}};f.bridge.api={getClientRoute:async()=>({...f.saved}),fetchProviderModels:async q=>{f.requests.push({...q});return fetch(q);},setClientRoute:async q=>{f.writes.push({...q});f.saved={...f.saved,...q};return{...f.saved};},getState:async()=>({...f.bridge.runtime}),setupWebsites:{}};globalThis.__gatewayCatalogFixture=f;return f;}
async function run(name,fn){root=createRoot(document.getElementById('root'));try{await fn();results.push({name,passed:true});}catch(error){results.push({name,passed:false,error:String(error)});}finally{await act(async()=>root.unmount());delete globalThis.__gatewayCatalogFixture;}console.log(JSON.stringify(results.at(-1)));}
try{
 await run('Trace-off stale partial cache is visible before a forced fresh catalog replaces it',async()=>{
  const fresh=deferred(),f=fixture(q=>q.refresh?fresh.promise:stale);await render(f);await ensureOpen();await wait(()=>ids().includes('a-cached'),'cached catalog not shown');assert.equal(modelValue(),'manual-choice');assert.ok(!modelTrigger().disabled,'cached catalog must remain selectable while refreshing');
  await wait(()=>f.requests.some(q=>q.providerId==='a'&&q.refresh===true),'missing refresh:true after cached catalog');
  await act(async()=>fresh.resolve(full));await wait(()=>ids().includes('a-gpt')&&ids().includes('a-gemini'),'fresh catalog not rendered');assert.equal(modelValue(),'manual-choice');assert.equal(f.writes.length,0);assert.deepEqual(ids(),['a-cached','a-claude','a-gemini','a-gpt','manual-choice'].sort());
 });
 await run('refresh failure preserves cached choices, the explicit selection and actionable Retry',async()=>{
  const fresh=deferred(),f=fixture(q=>q.refresh?fresh.promise:stale);await render(f);await ensureOpen();await wait(()=>ids().includes('a-cached'),'cached catalog not shown');await wait(()=>f.requests.some(q=>q.refresh===true),'missing refresh:true for failure case');await act(async()=>fresh.reject(Error('synthetic offline refresh')));await wait(()=>f.notices.some(n=>n[0]==='error'),'refresh rejection not reported');assert.deepEqual(ids(),['a-cached','manual-choice'].sort());assert.equal(modelValue(),'manual-choice');assert.equal(modelTrigger().disabled,false);assert.equal(f.writes.length,0);assert.ok(f.notices.some(n=>typeof n.at(-1)?.actionProps?.onClick==='function'),'refresh error lacks retry');
 });
 await run('late provider A refresh cannot overwrite provider B or its selected model',async()=>{
  const freshA=deferred(),freshB=deferred(),f=fixture(q=>q.providerId==='a'?(q.refresh?freshA.promise:stale):(q.refresh?freshB.promise:[row('b-cached')]));await render(f);await ensureOpen();await wait(()=>ids().includes('a-cached'),'A cache missing');await wait(()=>f.requests.some(q=>q.providerId==='a'&&q.refresh),'A refresh missing');const select=document.querySelector('select[aria-label="VS Code Copilot 使用的模型服务"]');await act(async()=>{select.value='b';select.dispatchEvent(new Event('change',{bubbles:true}));});await ensureOpen();await wait(()=>f.saved.providerId==='b'&&ids().includes('b-cached'),'B selection/cache missing');await wait(()=>f.requests.some(q=>q.providerId==='b'&&q.refresh),'B refresh missing');await act(async()=>freshB.resolve([row('b-cached'),row('b-fresh')]));await wait(()=>ids().includes('b-fresh'),'B fresh missing');await act(async()=>freshA.resolve(full));await flush();assert.deepEqual(ids(),['b-cached','b-fresh','manual-choice'].sort());assert.equal(modelValue(),'manual-choice');assert.equal(f.saved.providerId,'b');
 });
 await run('Trace OFF/ON/OFF keeps the complete conversational catalog without protocol-only filtering',async()=>{
  const f=fixture(()=>full);await render(f);await ensureOpen();await wait(()=>ids().includes('a-gemini'),'initial catalog missing');const expected=['a-cached','a-claude','a-gemini','a-gpt','manual-choice'].sort();for(const tracingEnabled of [false,true,false]){f.bridge.runtime={tracingEnabled};await render(f);await ensureOpen();await flush();assert.deepEqual(ids(),expected);assert.equal(modelValue(),'manual-choice');const byValue=v=>optionEls().find(o=>o.dataset.modelId===v)?.textContent??'';assert.ok(byValue('a-gemini').includes('需 Trace'),'Gemini-only model shows 需 Trace');assert.ok(!byValue('a-gpt').includes('需 Trace')&&!byValue('a-claude').includes('需 Trace')&&!byValue('a-cached').includes('需 Trace'),'direct VS Code models omit 需 Trace');}assert.equal(f.writes.length,0);
 });
 const passed=results.every(r=>r.passed);console.log(JSON.stringify({passed,results,target:base,scope:'P: actual React panel and picker logic; synthetic bridge and select DOM atom; no native configuration, real VS Code or API requests'}));if(!passed)process.exitCode=1;
}finally{dom.window.close();}
