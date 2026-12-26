import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import { build } from 'esbuild';
import { JSDOM, VirtualConsole } from 'jsdom';
import { rawTextPlugin } from '../build/raw-text-plugin.mjs';

const root = resolve(import.meta.dirname, '../..');
const bundle = await build({
  stdin: { contents: "export { renderTapViewerHtml } from './src/renderer/trace/viewerHtml';", resolveDir: root, loader: 'ts' },
  bundle: true, platform: 'node', format: 'esm', write: false, plugins: [rawTextPlugin], logLevel: 'silent'
});
const { renderTapViewerHtml } = await import('data:text/javascript;base64,' + Buffer.from(bundle.outputFiles[0].text).toString('base64'));
const errors = [];
const virtualConsole = new VirtualConsole();
virtualConsole.on('jsdomError', error => errors.push(String(error)));
const html = renderTapViewerHtml({ mode: 'static', state: { active: false, rootPath: 'isolated', sessions: [], traces: [] } });
const dom = new JSDOM(html, {
  url: 'http://127.0.0.1/', runScripts: 'dangerously', pretendToBeVisual: true, virtualConsole,
  beforeParse(window) {
    window.TextDecoder = TextDecoder;
    window.CSS = { escape: value => String(value).replace(/[^a-zA-Z0-9_-]/g, char => '\\' + char) };
    window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
  }
});
const checks = [];
function pass(label) { checks.push(label); console.log('PASS ' + label); }
const trace = body => ({ request: { method: 'POST', path: '/v1/responses', body }, response: { statusCode: 200 } });
const messages = body => dom.window.getMessages(trace(body));
const text = list => list.map(m => m.content.map(b => b.text ?? '').join('')).join('\n');
try {
  const jsonEqual = (a,b) => dom.window.diffValueText(a) === dom.window.diffValueText(b);
  const equalityCases = [
    [null,NaN], [Infinity,null], [undefined,null], [{optional:undefined},{}],
    [[undefined,NaN],[null,null]], [[1,2],[2,1]], [{x:1},{x:'1'}],
    [{schema:{type:'object',required:['x'],properties:{x:{type:'string'}}}},
     {schema:{properties:{x:{type:'string'}},required:['x'],type:'object'}}],
    [{x:null},{x:undefined}], [{x:1},{y:1}], [{},[]]
  ];
  let seed = 713;
  const random = n => { seed = (Math.imul(seed,1664525)+1013904223) >>> 0; return seed % n; };
  const payload = depth => {
    if(!depth) return [null,true,false,random(100),'正文😀'+random(100)][random(5)];
    if(random(2)) return Array.from({length:random(5)},()=>payload(depth-1));
    return Object.fromEntries(Array.from({length:random(5)},(_,n)=>['field'+n,payload(depth-1)]));
  };
  for(let n=0;n<250;n++){
    const value=payload(3);
    equalityCases.push([value,JSON.parse(JSON.stringify(value))],[value,payload(3)]);
  }
  for(const [a,b] of equalityCases) assert.equal(dom.window.diffValueEqual(a,b),jsonEqual(a,b));
  const largeSchema={description:'Large schema 正文😀'.repeat(60000),properties:{query:{type:'string'}}};
  const reorderedSchema={properties:{query:{type:'string'}},description:largeSchema.description};
  const stringifyEqual=dom.window.diffValueText;
  dom.window.diffValueText=()=>{throw Error('JSON comparison must not serialize a full payload');};
  try {
    assert.equal(dom.window.diffValueEqual(largeSchema,reorderedSchema),true);
    assert.equal(dom.window.diffValueEqual(largeSchema,{...reorderedSchema,description:largeSchema.description+'changed'}),false);
  } finally {dom.window.diffValueText=stringifyEqual;}
  pass('direct comparison matches prior JSON semantics across 511 cases and compares megabyte schemas without serialization');
  const sourceCases = [['deepseek-harness','DeepSeek Harness'],['cline','Cline'],['vscode','VS Code Copilot'],['copilot-cli','GitHub Copilot CLI'],['copilot','Copilot'],['future-client','future-client'],['unknown','未知']];
  const sourceSessions = sourceCases.map(([source],i) => ({id:'source-'+i,source,firstPrompt:'Synthetic source '+i,traceCount:1,startedAt:'2026-10-18T00:00:00Z'}));
  sourceSessions.push({id:'missing-source',firstPrompt:'Synthetic missing source',traceCount:1,startedAt:'2026-10-18T00:00:00Z'});
  dom.window.applyState({sessions:sourceSessions,traces:[],theme:'day'});
  dom.window.renderDashboard();
  for(const [i,[source,label]] of sourceCases.entries()) {
    assert.equal(dom.window.document.querySelector(`[data-sid="source-${i}"] .src-tag`).textContent,label);
    assert.equal(dom.window.document.querySelector(`[data-sfilter="${source}"]`).textContent,source==='deepseek-harness'?'DeepSeek':source==='vscode'?'Copilot':label);
    assert.equal(dom.window.sourceLabel(source),label);
  }
  assert.equal(dom.window.document.querySelector('[data-sid="missing-source"] .src-tag').textContent,'未知');
  dom.window.document.querySelector('[data-sfilter="deepseek-harness"]').click();
  assert.deepEqual(Array.from(dom.window.document.querySelectorAll('.dash-table tbody tr'),row=>row.dataset.sid),['source-0']);
  dom.window.eval("state.dashSourceFilter='all'");
  const harnessTrace={id:'source-detail',sessionId:'source-0',source:'deepseek-harness',turn:1,startedAt:'2026-10-18T00:00:00Z',request:{method:'POST',path:'/clients/deepseek-harness/v1/responses',model:'fixture',body:{input:'Synthetic request'}},response:{statusCode:200}};
  dom.window.applyState({sessions:[sourceSessions[0]],sessionTraces:{'source-0':[harnessTrace]},traces:[harnessTrace],theme:'day'});
  dom.window.eval("state.dashSourceFilter='claude-cli';renderDashboard()");
  assert.equal(dom.window.document.querySelector('[data-sfilter="claude-cli"]'),null);
  assert.equal(dom.window.document.querySelector('[data-sfilter="codex-cli"]'),null);
  assert.equal(dom.window.document.querySelector('[data-sfilter="deepseek-harness"]').textContent,'DeepSeek');
  dom.window.gotoSession('source-0');
  assert.equal(dom.window.document.querySelector('#detail .src-tag').textContent,'DeepSeek Harness');
  assert.ok(!dom.window.document.querySelector('#detail').textContent.includes('Copilot'));
  dom.window.gotoDashboard();
  dom.window.applyState({sessions:[],traces:[],theme:'day'});
  pass('source labels and filters include Harness and other catalog clients; unknown or missing identities never become Copilot');
  let metadataReads = 0;
  const orderRows = Array.from({length:600}, (_, index) => ({
    id:'order-'+index, sessionId:'order-session', turn:index+1,
    get startedAt(){ metadataReads++; return new Date(1700000000000+index*1000).toISOString(); },
    request:{model:'fixture'}, response:{statusCode:200}
  }));
  const initialOrder = dom.window.logicalTraceView(orderRows);
  const initialReads = metadataReads;
  for(let n=0;n<100;n++) assert.equal(dom.window.logicalTraceView(orderRows),initialOrder);
  assert.equal(metadataReads,initialReads,'cached row and detail lookups must not rescan every request');
  dom.window.applyState({sessions:[{id:'order-session',traceCount:600,source:'codex-cli'}],sessionTraces:{'order-session':orderRows},traces:[]});
  dom.window.mergeTrace({...orderRows[599],mainOrdinal:900},'order-session');
  const correctedOrder = dom.window.logicalTraceView(orderRows);
  assert.notEqual(correctedOrder,initialOrder);
  assert.equal(correctedOrder.meta.get('order-599').mainOrdinal,900,'same-ID SSE corrections invalidate logical metadata');
  orderRows.push({id:'order-600',sessionId:'order-session',turn:601,startedAt:'2026-10-28T00:00:00Z'});
  assert.equal(dom.window.logicalTraceView(orderRows).ordered.length,601);
  assert.equal(dom.window.logicalTraceView(orderRows.slice(-4)).ordered.length,4,'a replacement page cannot reuse the prior window');
  pass('repeated metadata lookups stay constant-cost while SSE corrections, appends and replacement pages rebuild logical order');
  const message = (role, text) => ({role,content:[{type:'input_text',text}]});
  const diffOld = trace({input:[message('user','First question'),message('assistant','Stable answer'),message('user','Final question')],instructions:'Old system',temperature:0,tools:[{type:'function',name:'lookup',description:'old',parameters:{type:'object'}}]});
  const diffNew = trace({input:[message('user','First question'),message('assistant','Inserted intermediate result'),message('assistant','Stable answer'),message('user','Final question updated')],instructions:'New system',temperature:1,tools:[{type:'function',name:'lookup',description:'new',parameters:{type:'object',required:['query']}}]});
  const changed = dom.window.structuralDiff(diffOld,diffNew);
  assert.equal(changed.newMsgCount,1);
  assert.equal(changed.modifiedMsgCount,1);
  assert.equal(changed.removedMsgCount,0);
  assert.equal(changed.systemChanged,true);
  assert.equal(changed.changedTools.length,1);
  assert.deepEqual(Array.from(changed.fieldChanges,x=>x.key),['temperature']);
  const identical = dom.window.structuralDiff(diffOld,diffOld);
  assert.equal(identical.msgRows.length,1);assert.equal(identical.msgRows[0].type,'same');
  assert.equal(identical.toolsChanged,false);assert.equal(identical.systemChanged,false);assert.equal(identical.fieldChanges.length,0);
  const compacted = dom.window.structuralDiff(diffOld,trace({input:[{type:'compaction',encrypted_content:'xwxc1:'+Buffer.from('Verified compact summary').toString('base64')},message('user','Continue after compact')]}));
  assert.ok(compacted.removedMsgCount>0);assert.ok(compacted.newMsgCount>0);
  assert.match(dom.window.renderStructuralDiff(compacted),/Verified compact summary/);
  pass('comparison preserves inserted-message order, detects message/system/tool/parameter changes, and shows a compact boundary without inventing prior content');
  const retained = {source:'codex-cli',totalTokens:165,usageByModel:{'retained-fixture':{version:2,input:100,cacheRead:60,cacheCreation:0,output:5,total:165,capturedCost:{cost:.003,complete:true}}}};
  dom.window.applyState({sessions:[],usageSummaries:[retained],traces:[],theme:'day'});
  dom.window.eval('tokenMatrixOpen=true;renderDashboard()');
  assert.equal(dom.window.document.querySelector('.dash-hero-num').textContent,'$0.003');
  assert.match(dom.window.document.querySelector('.dash-matrix').textContent,/retained-fixture/);
  assert.equal(dom.window.document.querySelectorAll('.dash-table tbody tr').length,0);
  dom.window.eval("state.dashSourceFilter='claude-cli';renderDashboard()");
  assert.equal(dom.window.document.querySelector('[data-sfilter="claude-cli"]'),null);
  assert.equal(dom.window.document.querySelector('.dash-hero-num').textContent,'$0.003','an unavailable source resets to All');
  dom.window.eval("state.dashSourceFilter='all';tokenMatrixOpen=false");
  dom.window.applyState({sessions:[],usageSummaries:[],traces:[],theme:'day'});
  const firstDelete = dom.window.confirmDeleteSession('fixture');
  const usageOption = dom.window.document.querySelector('#confirmDeleteUsage');
  assert.equal(usageOption.checked,false);
  usageOption.checked=true;
  dom.window.closeConfirmDelete(false);
  assert.equal(await firstDelete,false);
  const secondDelete = dom.window.confirmDeleteSession('fixture');
  assert.equal(usageOption.checked,false);
  dom.window.closeConfirmDelete(false); await secondDelete;
  pass('retained usage remains visible without detail rows, respects source filters, and deletion opt-in resets on every opening');
  dom.window.applyState({sessions:[{id:'nav',source:'codex-cli',firstPrompt:'Navigation fixture',traceCount:1,startedAt:'2026-10-13T00:00:00Z'}],traces:[],theme:'day'});
  dom.window.gotoSession('nav');
  assert.equal(dom.window.document.querySelector('#brandHome').textContent,'返回');
  assert.equal(dom.window.document.querySelector('#brandHome').dataset.nav,'dashboard');
  assert.equal(dom.window.document.querySelector('#crumbs').textContent,'');
  assert.equal(dom.window.document.querySelector('#generatedAt').textContent,'');
  dom.window.document.querySelector('#brandHome').click();
  await new Promise(resolve => setTimeout(resolve, 30));
  assert.equal(dom.window.document.querySelector('#appRoot').dataset.view,'dashboard');
  assert.equal(dom.window.document.querySelector('#brandHome').textContent,'Trace');
  pass('detail toolbar replaces Trace with Back, omits duplicated title and status, and returns to overview');
  const capturedUsage = { version:2, input:100, output:5, cacheRead:60, cacheCreation:0, total:165, incompleteFields:['cacheWrite'], capturedCost:{cost:.003,complete:true} };
  const monetaryBefore = JSON.stringify(capturedUsage);
  assert.equal(dom.window.fmtCost(.000039), '$0.000039', 'positive tiny prices do not round to a displayed zero');
  const whollyUnknown = dom.window.mergeModelUsage({}, {'unknown-id':{...capturedUsage,capturedCost:{cost:null,complete:false}}});
  assert.equal(whollyUnknown['unknown-id'].capturedCost.cost, undefined);
  assert.doesNotMatch(dom.window.renderTokenMatrix([{usageByModel:whollyUnknown}]), /\$0\.0000/);
  assert.equal(dom.window.sessionCostInfo({usageByModel:{'provider-only-id':capturedUsage}}).cost, .003);
  assert.match(dom.window.renderTokenMatrix([{usageByModel:{'provider-only-id':capturedUsage}}]), /\$0\.003/);
  const mergedCosts = dom.window.mergeModelUsage({}, {'same-id':capturedUsage});
  dom.window.mergeModelUsage(mergedCosts, {'same-id':{...capturedUsage,capturedCost:{cost:.009,complete:true}}});
  assert.equal(mergedCosts['same-id'].capturedCost.cost, .012, 'different service prices sum without global repricing');
  dom.window.mergeModelUsage(mergedCosts, {'same-id':{...capturedUsage,capturedCost:{cost:null,complete:false}}});
  assert.equal(mergedCosts['same-id'].capturedCost.cost, .012);
  assert.equal(mergedCosts['same-id'].capturedCost.complete, false);
  assert.match(dom.window.renderTokenMatrix([{usageByModel:mergedCosts}]), /\$0\.012<\/td>/);
  const monetaryTrace = {request:{model:'provider-only-id',apiType:'responses'}, usage:{version:2,inputUncachedTokens:100,inputTotalTokens:160,inputIncludesCache:true,cacheReadTokens:60,outputTokens:5,totalTokens:165,incompleteFields:['cacheWrite']}, costSnapshot:{version:1,knownCostUsd:.003,costComplete:true}};
  const liveUsage = dom.window.accumUsageByModel({}, monetaryTrace);
  assert.equal(liveUsage['provider-only-id'].capturedCost.cost, .003);
  assert.equal(liveUsage['provider-only-id'].capturedCost.complete, true);
  monetaryTrace.costSnapshot = {version:1,knownCostUsd:null,costComplete:false};
  assert.equal(dom.window.accumUsageByModel(liveUsage, monetaryTrace)['provider-only-id'].capturedCost.cost, .003);
  assert.equal(JSON.stringify(capturedUsage), monetaryBefore);
  const failedUsage = dom.window.accumUsageByModel(liveUsage, {request:{model:'provider-only-id'},response:{statusCode:400},costSnapshot:{version:1,knownCostUsd:null,costComplete:false}});
  assert.equal(failedUsage['provider-only-id'].capturedCost.cost, .003);
  assert.equal(failedUsage['provider-only-id'].capturedCost.complete, false);
  const partialMatrix=dom.window.document.createElement('section');
  partialMatrix.innerHTML=dom.window.renderTokenMatrix([{usageByModel:failedUsage}]);
  assert.equal(partialMatrix.querySelector('tbody td:nth-child(2)').textContent,'100','missing usage does not star or hide the reliable input subtotal');
  assert.equal(partialMatrix.querySelector('tbody td:nth-child(2) span'),null);
  assert.match(partialMatrix.querySelector('tbody td:last-child').textContent,/\$0\.003/,'frozen known fees survive the missing request');
  const legacyRule = {modelId:'historical-time-fixture',tokens:['historical-time-fixture'],match:'exact',protocol:'openai',input:2,output:8,peak:{peakWindowsUtc:[[1,4]],offPeakMultiplier:.5}};
  dom.window.eval('PRICE_RULES.push('+JSON.stringify(legacyRule)+')');
  const legacyUsage = {inputUncachedTokens:100,cacheReadTokens:0,cacheCreationTokens:0,inputTotalTokens:100,outputTokens:5};
  const legacyBands = date => dom.window.accumUsageBands(undefined,'historical-time-fixture',undefined,{startedAt:date},legacyUsage);
  assert.equal(legacyBands('2026-10-13T04:00:01Z')[0].offPeak,true);
  assert.equal(legacyBands('2026-10-13T02:00:00Z')[0].offPeak,false);
  pass('captured monetary amounts agree in LIVE sessions and model totals, preserve partial subtotals and provider prices');
  const arkRule = {modelId:'ark-implicit-fixture',tokens:['ark-implicit-fixture'],match:'exact',protocol:'openai',input:.8906,output:4.45301,cacheRead:.17812,cacheWritePolicy:'input',cacheWritePolicySource:'official'};
  dom.window.eval('PRICE_RULES.push('+JSON.stringify(arkRule)+')');
  const arkUsage={version:2,input:51,inputTotal:51,inputTotalComplete:true,output:99,reasoning:98,cacheRead:0,cacheCreation:0,total:150,incompleteFields:['cacheWrite'],capturedCost:{cost:.00048626859,complete:true}};
  const arkMatrix=dom.window.document.createElement('section');arkMatrix.innerHTML=dom.window.renderTokenMatrix([{usageByModel:{'ark-implicit-fixture':arkUsage}}]);
  assert.equal(arkMatrix.querySelector('tbody td:nth-child(4)').textContent,'—','unreported separate write count is not invented as zero');
  assert.doesNotMatch(arkMatrix.querySelector('tbody').textContent,/\*/,'ordinary input billing has no false missing-charge marker');
  assert.doesNotMatch(arkMatrix.querySelector('tfoot').textContent,/\*/);
  assert.match(arkMatrix.querySelector('tbody td:last-child').textContent,/\$0\.000486269/);
  const realGap=dom.window.renderTokenMatrix([{usageByModel:{'ark-implicit-fixture':{...arkUsage,incompleteFields:['cacheWrite','output'],capturedCost:{cost:.0000454206,complete:false}}}}]);
  assert.match(realGap,/\$0\.0000454206<\/td>/,'genuine missing output is still incomplete');
  pass('implicit cache creation included in ordinary input has complete fees and no misleading counter stars; genuine missing output stays marked');
  const unknownTrace = {id:'no-usage',request:{model:'missing-model'},response:{statusCode:200},usage:{version:2,incompleteFields:['input','cacheRead','cacheWrite','output','total']}};
  assert.match(dom.window.railRowHtml(unknownTrace,false), /— tok/);
  assert.match(dom.window.renderMetrics(unknownTrace,unknownTrace.usage), /—<\/b>/);
  assert.doesNotMatch(dom.window.railRowHtml(unknownTrace,false), />0 tok</);
  const partialSession = {id:'partial',source:'codex-cli',startedAt:'2026-10-13T00:00:00Z',firstPrompt:'Partial fixture',traceCount:2,totalTokens:47801222,usageByModel:{'missing-model':{version:2,input:12345678,output:987654,cacheRead:34567890,cacheCreation:0,total:47801222,incompleteFields:['total'],capturedCost:{cost:null,complete:false}}}};
  dom.window.applyState({sessions:[partialSession],traces:[],theme:'day'});
  dom.window.gotoDashboard();
  assert.equal(dom.window.document.querySelector('.dash-hero-num').textContent,'47,801,222');
  assert.equal(dom.window.document.querySelector('td[data-col="tokens"]').textContent,'47,801,222');
  assert.equal(dom.window.document.querySelector('td[data-col="tokens"] span'),null);
  dom.window.eval('tokenMatrixOpen = true; renderDashboard()');
  assert.equal(dom.window.document.querySelector('.dash-hero-num').textContent,'—');
  assert.match(dom.window.document.querySelector('.dash-matrix').textContent,/47,801,222/);
  assert.doesNotMatch(dom.window.document.querySelector('.dash-matrix').textContent,/\d\*/);
  assert.equal(dom.window.document.querySelector('.dash-matrix tbody td:nth-child(6) span'),null);
  assert.match(dom.window.document.querySelector('.dash-matrix-note').textContent,/Token 按请求累计/);
  dom.window.eval('tokenMatrixOpen = false');
  pass('missing usage stays unknown in detail and rail; dashboard shows exact known token subtotal and never invents zero cost');
  const longPrompt = '完整用户请求正文'.repeat(1000);
  dom.window.applyState({sessions:[{...partialSession,firstPrompt:longPrompt}],traces:[]});
  dom.window.gotoDashboard();
  const promptCell = dom.window.document.querySelector('td[data-col="first"]');
  assert.ok(promptCell.querySelector('.dash-first-title').textContent.length<=161,'a long fallback prompt must not turn a dashboard row into an entire transcript');
  assert.equal(promptCell.title,longPrompt);
  const fullTitle = '保持完整的会话标题'.repeat(12);
  dom.window.applyState({sessions:[{...partialSession,firstPrompt:longPrompt,title:fullTitle}],traces:[]});
  dom.window.gotoDashboard();
  assert.ok(dom.window.document.querySelector('.dash-first-title').textContent.length<=81);
  pass('session labels and huge fallback prompts stay compact, with the captured first prompt available in the tooltip');
  dom.window.applyState({active:true,sessions:[{...partialSession,updatedAt:new Date().toISOString(),liveAt:new Date().toISOString(),firstModel:'long-model-id'.repeat(100),lastTurnError:true}],traces:[]});
  dom.window.gotoDashboard();
  assert.equal(dom.window.document.querySelector('.dash-status').textContent,'ERR');
  assert.equal(dom.window.document.querySelector('.dash-time').children.length,1);
  assert.equal(dom.window.document.querySelector('.dash-first-meta,.dash-status.live'),null);
  assert.equal(dom.window.document.querySelector('.dash-model').title,'long-model-id'.repeat(100));
  dom.window.applyState({active:true,sessions:[{...partialSession,updatedAt:new Date().toISOString(),lastTurnError:false}],traces:[]});
  dom.window.gotoDashboard();
  assert.equal(dom.window.document.querySelector('.dash-status'),null);
  pass('active dashboard sessions omit LIVE and stacked metadata; only the last failed main turn has an inline ERR');
  const goodPoint = {version:1,atMs:1,priceRule:{modelId:'provider-only-id'},tokens:165,knownCostUsd:.003,costComplete:true};
  const lostPoint = {version:1,atMs:2,priceRule:{modelId:'provider-only-id'},tokens:null,knownCostUsd:null,costComplete:false,unpricedReasons:['incomplete_usage']};
  const baseSession = {id:'cost-good',source:'codex-cli',clientConversationKey:'same-thread',firstPrompt:'Known amount',startedAt:'2026-10-13T00:00:00Z',traceCount:1,totalTokens:165,nativeUsage:[goodPoint],usageByModel:{'provider-only-id':capturedUsage}};
  const lostSession = {...baseSession,id:'cost-lost',hidden:true,traceCount:1,totalTokens:0,nativeUsage:[lostPoint],usageByModel:{'provider-only-id':{...capturedUsage,input:0,output:0,cacheRead:0,total:0,capturedCost:{cost:null,complete:false}}}};
  dom.window.applyState({sessions:[baseSession,lostSession],traces:[]});
  dom.window.gotoDashboard();dom.window.eval('tokenMatrixOpen=true;renderDashboard()');
  assert.equal(dom.window.document.querySelector('.dash-hero-num').textContent,'$0.003');
  assert.equal(dom.window.document.querySelector('td[data-col="cost"]').textContent,'$0.003');
  assert.equal(dom.window.document.querySelector('.dash-unpriced-badge'),null);
  assert.equal(dom.window.document.querySelector('.dash-unpriced-report'),null);
  assert.doesNotMatch(dom.window.document.querySelector('.dash').textContent,/未计价|费用缺项|有未计价部分/);
  assert.ok([...dom.window.document.querySelectorAll('.dash-matrix tr')].every(row=>!row.lastElementChild.textContent.includes('*')));
  assert.equal(dom.window.logicalConversationSessions([baseSession,lostSession])[0].traceCount,2,'hidden fragments count their physical requests once');
  const accountingSession = (id, source, cost, extra = {}) => ({
    ...baseSession, id, source, clientConversationKey:id,
    cacheHitUsage:{inputTokens:160,cacheReadTokens:60,knownRequests:1,excludedRequests:0},
    usageByModel:{[id]:{...capturedUsage,capturedCost:{cost,complete:true}}},
    nativeUsage:undefined, ...extra
  });
  const helpers = ['title','count','policy','patch','memory','utility'].map(kind =>
    accountingSession('helper-'+kind,'claude-cli',.01,{hidden:true,auxiliary:kind,firstPrompt:''}));
  const visible = accountingSession('visible','codex-cli',.003);
  const attached = accountingSession('attached','codex-cli',.004,{hidden:true,auxiliary:'title',clientConversationKey:'visible',firstPrompt:''});
  const orphan = accountingSession('orphan-agent','claude-cli',.02,{hidden:true,auxiliary:'subagent',firstPrompt:''});
  const internal = accountingSession('maintenance','claude-cli',.03,{firstPrompt:'## Memory Writing Agent: Phase 1'});
  const kept = accountingSession('kept-helper','claude-cli',.003,{hidden:true,auxiliary:'utility'});
  const allCosts = [visible,attached,...helpers,orphan,internal];
  dom.window.applyState({sessions:allCosts,usageSummaries:[kept],traces:[]});
  dom.window.eval('tokenMatrixOpen=true;renderDashboard()');
  assert.equal(dom.window.document.querySelector('.dash-hero-num').textContent,'$0.12');
  assert.equal(dom.window.document.querySelector('.dash-matrix tfoot td:last-child').textContent,'$0.12');
  assert.equal(dom.window.document.querySelector('.dash-matrix tbody').rows.length,11);
  assert.equal(dom.window.document.querySelector('.dash-hero-stat:nth-child(2) .dash-hs-val').textContent,'11');
  assert.equal(dom.window.document.querySelector('[data-cache-hit-rate] .dash-hs-val').textContent,'37.5%');
  assert.equal(dom.window.document.querySelector('[data-sid="helper-utility"]'),null);
  assert.equal(dom.window.document.querySelector('[data-sid="orphan-agent"]'),null);
  assert.equal(dom.window.document.querySelector('[data-sid="maintenance"]'),null);
  assert.equal(dom.window.document.querySelectorAll('.dash-table tbody tr').length,1);
  assert.equal(dom.window.document.querySelector('[data-sid="visible"] td[data-col="cost"]').textContent,'$0.007');
  dom.window.eval("state.dashSourceFilter='claude-cli';renderDashboard()");
  assert.equal(dom.window.document.querySelector('.dash-hero-num').textContent,'$0.113');
  assert.equal(dom.window.document.querySelector('.dash-matrix tbody').rows.length,9);
  assert.ok(dom.window.currentPricingModelIds().includes('kept-helper'),'retained helper models remain in the price table');
  dom.window.eval("state.dashSourceFilter='all'");
  pass('all helper kinds, orphan agents, maintenance and retained usage enter totals and source filters; attached fragments count once and keep conversation labels');
  const priceRule = (input,output) => ({modelId:'live-price-fixture',tokens:['live-price-fixture'],match:'exact',protocol:'openai',input,output,cacheRead:0,cacheWrite:0,source:'models.dev'});
  const priceUsage = {version:2,input:1000000,output:1000000,cacheRead:0,cacheCreation:0,total:2000000};
  const priceState = {sessions:[
    {id:'legacy-price',source:'codex-cli',firstPrompt:'Legacy price',startedAt:baseSession.startedAt,usageByModel:{'live-price-fixture':priceUsage}},
    {id:'frozen-price',source:'codex-cli',firstPrompt:'Frozen price',startedAt:baseSession.startedAt,usageByModel:{'live-price-fixture':{...priceUsage,capturedCost:{cost:.25,complete:true}}}}
  ],traces:[]};
  let servedRules = [priceRule(2,10)], priceFailure = false;
  const priceEvents = [];
  const live = new JSDOM(renderTapViewerHtml({mode:'live',state:priceState}),{
    url:'http://127.0.0.1/',runScripts:'dangerously',pretendToBeVisual:true,virtualConsole,
    beforeParse(window){
      window.TextDecoder=TextDecoder;
      window.CSS={escape:value=>String(value)};
      window.matchMedia=()=>({matches:false,addEventListener(){},removeEventListener(){}});
      window.fetch=async url=>{
        if(url==='api/prices'){
          if(priceFailure) throw Error('Synthetic offline');
          return {ok:true,json:async()=>({rules:servedRules})};
        }
        return {ok:true,json:async()=>url==='api/theme'?{}:priceState};
      };
      window.EventSource=class {
        constructor(){this.listeners={};priceEvents.push(this);}
        addEventListener(kind,callback){this.listeners[kind]=callback;}
        close(){}
      };
    }
  });
  try {
    await new Promise(resolve=>setTimeout(resolve,0));
    assert.equal(live.window.findModelPrice('live-price-fixture').input,2,'startup reads backend rules');
    live.window.eval('tokenMatrixOpen=true;renderDashboard()');
    assert.equal(live.window.document.querySelector('.dash-hero-num').textContent,'$12.25');
    live.window.openPricing();
    await new Promise(resolve=>setTimeout(resolve,0));
    servedRules=[priceRule(4,20)];
    priceEvents[0].listeners.pricing();
    await new Promise(resolve=>setTimeout(resolve,0));
    assert.equal(live.window.findModelPrice('live-price-fixture').input,4);
    assert.equal(live.window.document.querySelector('.dash-hero-num').textContent,'$24.25','legacy estimates refresh; captured cost remains frozen');
    assert.equal(live.window.document.querySelector('.pricing-table tbody tr').cells[3].textContent,'$4');
    priceFailure=true;
    await live.window.refreshPriceViews();
    assert.equal(live.window.findModelPrice('live-price-fixture').input,4,'offline keeps the last good live prices');
    const pendingPrices=[];
    live.window.fetch=()=>new Promise(resolve=>pendingPrices.push(resolve));
    const older=live.window.loadLivePriceRules(),newer=live.window.loadLivePriceRules();
    pendingPrices[1]({ok:true,json:async()=>({rules:[priceRule(6,30)]})});await newer;
    pendingPrices[0]({ok:true,json:async()=>({rules:[priceRule(1,5)]})});await older;
    assert.equal(live.window.findModelPrice('live-price-fixture').input,6,'an older response cannot replace newer prices');
    live.window.fetch=async()=>({ok:true,json:async()=>({rules:[]})});
    await live.window.loadLivePriceRules();
    assert.equal(live.window.findModelPrice('live-price-fixture'),undefined,'an empty current catalog does not resurrect bundled rules');
  } finally {live.window.__xwxTraceDispose?.();live.window.close();}
  pass('live prices refresh at startup and on backend events, update open tables and legacy costs, retain frozen charges and offline cache, and reject stale responses');
  const historical={...lostSession,id:'historical',hidden:false,clientConversationKey:'historical',traceCount:10,nativeUsage:undefined};
  dom.window.applyState({sessions:[historical],traces:[]});dom.window.gotoDashboard();
  assert.equal(dom.window.document.querySelector('.dash-unpriced-badge'),null);
  assert.equal(dom.window.document.querySelector('td[data-col="cost"]').textContent,'—');
  assert.doesNotMatch(dom.window.document.querySelector('.dash').textContent,/未计价|费用缺项/);
  const aliasMatrix=dom.window.document.createElement('section');
  aliasMatrix.innerHTML=dom.window.renderTokenMatrix([{usageByModel:{'provider-only-id':{...capturedUsage,servedModel:'actual-upstream-model'}}}]);
  assert.equal(aliasMatrix.querySelector('tbody td:first-child').textContent,'provider-only-id');
  assert.match(aliasMatrix.querySelector('tbody td:first-child span').title,/actual-upstream-model/);
  assert.doesNotMatch(aliasMatrix.textContent,/\*|未计价/);
  const zeroSession={...baseSession,id:'zero',clientConversationKey:'zero-thread',nativeUsage:[{...goodPoint,knownCostUsd:0}],usageByModel:{'provider-only-id':{...capturedUsage,capturedCost:{cost:0,complete:true}}}};
  dom.window.applyState({sessions:[zeroSession],traces:[]});dom.window.gotoDashboard();
  assert.equal(dom.window.document.querySelector('td[data-col="cost"]').textContent,'$0.0000');
  assert.equal(dom.window.document.querySelector('.dash-unpriced-report'),null);
  dom.window.eval('tokenMatrixOpen=false');
  pass('dashboard keeps known, zero and unknown amounts without fallback badges or stars; model aliases remain available on hover');


  dom.window.localStorage.setItem('xwxTraceLang','zh');
  dom.window.applyViewerPreferences({language:'en'});
  assert.equal(dom.window.document.documentElement.lang,'en');
  assert.equal(dom.window.document.querySelector('th[data-col="cost"]').textContent,'Est. Cost');
  assert.equal(dom.window.document.querySelector('#langToggle'),null);
  dom.window.applyViewerPreferences({language:'zh-TW'});
  assert.equal(dom.window.document.documentElement.lang,'zh-TW');
  assert.equal(dom.window.L('返回','Back'),'返回');
  assert.equal(dom.window.requestLabel(42),'請求 42');
  dom.window.applyViewerPreferences({language:'ja'});
  assert.equal(dom.window.requestLabel(42),'リクエスト 42');
  dom.window.applyViewerPreferences({language:'zh-CN'});
  pass('Viewer follows application language, ignores its old independent choice, and removes the language switch');
  const defaults = dom.window.readDashColWidths();
  assert.equal(defaults.started,166);
  assert.equal(defaults.model,120);
  dom.window.localStorage.setItem('xwxTraceDashCols',JSON.stringify({first:300}));
  const savedColumns = dom.window.readDashColWidths();
  assert.equal(savedColumns.first,300);
  assert.equal(savedColumns.started,166);
  dom.window.localStorage.removeItem('xwxTraceDashCols');
  pass('fresh public column defaults adapt while this product preserves explicit column widths');
  const railTraces = Array.from({length:600},(_,i)=>({id:'rail-'+i,sessionId:'rail-batch',turn:i+1,startedAt:new Date(1791849600000+i*1000).toISOString(),request:{model:'fixture'},usage:{totalTokens:0,inputUncachedTokens:0,inputTotalTokens:0}}));
  dom.window.applyState({sessions:[{id:'rail-batch',startedAt:railTraces[0].startedAt,traceCount:600}],traces:railTraces,currentSessionId:'rail-batch'});
  dom.window.gotoSession('rail-batch');
  assert.equal(dom.window.currentTrace().id,'rail-599','first visit opens the latest request without following new arrivals');
  assert.equal(dom.window.document.querySelectorAll('#traceList .row').length,200);
  const stableRow = dom.window.document.querySelector('[data-id="rail-599"]');
  const stableDetail = dom.window.document.querySelector('#detail .metrics');
  dom.window.loadRailRows('top');
  assert.equal(dom.window.document.querySelector('[data-id="rail-599"]'),stableRow);
  assert.equal(dom.window.document.querySelector('#detail .metrics'),stableDetail);
  assert.equal(dom.window.document.querySelectorAll('#traceList .row').length,400);
  pass('larger request batches preserve existing row DOM and the opened detail when history expands');
  dom.window.document.querySelector('#traceList').scrollTop=151;
  dom.window.document.querySelector('#detail').scrollTop=37;
  dom.window.gotoDashboard();
  dom.window.gotoSession('rail-batch');
  assert.equal(dom.window.currentTrace().id,'rail-599');
  assert.equal(dom.window.document.querySelector('#traceList').scrollTop,151);
  assert.equal(dom.window.document.querySelector('#detail').scrollTop,37);
  assert.equal(dom.window.document.querySelectorAll('#traceList .row').length,400);
  assert.match(dom.window.sessionPageUrl('rail-batch',undefined,200,400),/before=400/);
  pass('returning restores selection, detail scroll and the expanded rail window; older pages use an exclusive bound');
  dom.window.applyState({sessions:[],traces:[],theme:'night'});
  assert.equal(dom.window.document.documentElement.dataset.theme,'night');
  dom.window.applyState({sessions:[],traces:[],theme:'day'});
  assert.equal(dom.window.document.documentElement.dataset.theme,'day');
  pass('dashboard and reading view use the app preference after state refresh');
  const { readFile } = await import('node:fs/promises');
  const { createRequire } = await import('node:module');
  const { formatBytes } = createRequire(import.meta.url)(resolve(root, 'src/shared/format-bytes.browser.js'));
  const capacityCases = JSON.parse(await readFile(resolve(root, 'src/shared/format-bytes-cases.json'), 'utf8'));
  for (const [value, expected] of capacityCases) {
    assert.equal(formatBytes(value), expected);
    assert.equal(dom.window.bytes(value), expected);
  }
  for (const value of [null, undefined, -1, NaN, Infinity, '1062754382']) {
    assert.equal(formatBytes(value), '0 B'); assert.equal(dom.window.bytes(value), '0 B');
  }
  pass('renderer/backend helper and embedded dashboard agree on byte units including the reported value and TB');

  const liveRecord = {...monetaryTrace,id:'live-price-1',sessionId:'live-price-session',source:'codex-cli',turn:1,startedAt:'2026-10-13T00:00:00.000Z',completedAt:'2026-10-13T00:00:01.000Z',costSnapshot:{version:1,knownCostUsd:.003,costComplete:true}};
  const freshState = () => ({sessions:[],sessionTraces:{},currentSessionId:''});
  const liveSummary = () => JSON.parse(dom.window.eval('JSON.stringify(state.sessions[0])'));
  dom.window.applyState(freshState());
  dom.window.mergeLiveTrace(liveRecord,false);
  const once = liveSummary();
  dom.window.mergeLiveTrace({...liveRecord},false);
  assert.deepEqual(liveSummary(),once,'duplicate event does not charge twice');
  // State hydration includes the record but has not loaded its detail bucket.
  dom.window.eval('state.sessionTraces = {}');
  dom.window.applyState({sessions:[JSON.parse(JSON.stringify(once))],sessionTraces:{}});
  dom.window.mergeLiveTrace({...liveRecord},false);
  assert.deepEqual(liveSummary(),once,'hydration followed by SSE does not charge an already summarized turn');
  dom.window.mergeLiveTrace({...liveRecord,id:'live-price-2',turn:2},false);
  assert.equal(liveSummary().usageByModel['provider-only-id'].capturedCost.cost,.006);
  assert.equal(liveSummary().totalTokens,330);
  assert.equal(liveSummary().traceCount,2);
  dom.window.mergeLiveTrace({...liveRecord,id:'live-price-2',turn:2},false);
  assert.equal(liveSummary().usageByModel['provider-only-id'].capturedCost.cost,.006);
  dom.window.applyState(freshState());
  pass('LIVE monetary and token totals count each physical turn once across state hydration and duplicate delivery');
  dom.window.applyState(freshState());
  const gapLive={...liveRecord,id:'gap-live-1',sessionId:'gap-live-session'};
  dom.window.mergeLiveTrace(gapLive,false);
  const failedLive={...gapLive,id:'gap-live-2',turn:2,response:{statusCode:502},usage:{incompleteFields:['input','output','total']},costSnapshot:lostPoint};
  dom.window.mergeLiveTrace(failedLive,false);
  dom.window.mergeLiveTrace(failedLive,false);
  dom.window.renderDashboard();
  assert.equal(dom.window.document.querySelector('.dash-unpriced-badge'),null);
  assert.equal(liveSummary().traceCount,2);
  assert.equal(liveSummary().usageByModel['provider-only-id'].capturedCost.cost,.003);
  pass('a failed request and its duplicate preserve the known fee without a fallback badge');

  assert.equal(text(messages({ input: '字符串输入 🌿' })), '字符串输入 🌿');
  pass('Responses string input remains visible in reading view');
  for (const prefix of ['xwxc1:']) {
    const input = [{ type: 'compaction', encrypted_content: prefix + Buffer.from('中文摘要 🌿\n保留换行').toString('base64') }, { role: 'user', content: 'continue' }];
    const body = { input }, before = JSON.stringify(body);
    const result = messages(body);
    assert.equal(result.length, 2);
    assert.equal(result[0].role, 'compaction');
    assert.equal(result[0].content[0].text, '中文摘要 🌿\n保留换行');
    assert.deepEqual(result[0].content[0].rawBlock, input[0]);
    assert.equal(JSON.stringify(body), before);
  }
  pass('native and legacy compact summaries decode UTF8 without changing captured items');
  for (const type of ['compaction', 'compaction_summary', 'context_compaction']) {
    const body = { input: [{ type, encrypted_content: 'opaque-provider-payload' }] };
    const result = messages(body);
    assert.equal(result[0].role, type);
    assert.doesNotMatch(text(result), /opaque-provider-payload|由上游 provider 生成/);
    assert.match(text(result), /不透明/);
    assert.equal(result[0].content[0].rawBlock.encrypted_content, 'opaque-provider-payload');
  }
  assert.match(text(messages({ input: [{ type: 'compaction', encrypted_content: 'xwxc1:%%%' }] })), /无法解码/);
  pass('opaque and malformed compact payloads retain raw evidence without guessing origin or text');
  const restored = trace({ previous_response_id: 'response-earlier', input: 'ONLY_CURRENT_REQUEST' });
  restored.upstream = { requestBody: { input: [{ role: 'user', content: 'HISTORY_ONLY_UPSTREAM' }, { role: 'user', content: 'ONLY_CURRENT_REQUEST' }] } };
  const before = JSON.stringify(restored);
  const current = dom.window.getMessages(restored);
  assert.equal(current.length, 1);
  assert.equal(text(current), 'ONLY_CURRENT_REQUEST');
  assert.doesNotMatch(dom.window.renderReadView(restored), /HISTORY_ONLY_UPSTREAM/);
  assert.equal(JSON.stringify(restored), before);
  const compactOnly = trace({ input: [{ type: 'compaction', encrypted_content: 'opaque-checkpoint' }, { role: 'user', content: 'after compact' }] });
  compactOnly.upstream = restored.upstream;
  assert.equal(dom.window.getMessages(compactOnly).length, 2);
  assert.doesNotMatch(dom.window.renderReadView(compactOnly), /HISTORY_ONLY_UPSTREAM/);
  pass('previous response and compact requests never borrow restored upstream history for reading');
  const trigger = messages({ input: [{ type: 'compaction_trigger' }] });
  assert.equal(trigger[0].role, 'compaction_trigger');
  assert.doesNotMatch(text(trigger), /Deck 在此处替客户端发起/);
  pass('compact trigger labels only the captured marker rather than inferring an operation');
  const native = trace({ input:'only current request' });
  native.response.body = { status:'completed', output:[
    { type:'reasoning', summary:[{ type:'summary_text', text:'native reasoning' }] },
    { type:'message', role:'assistant', content:[{ type:'output_text', text:'NATIVE_RESPONSE_READY' }] },
    { type:'custom_tool_call', call_id:'native-call', name:'exec', input:'read fixture' }
  ] };
  native.sse = { events:[{ event:'response.completed', data:'{}' }] };
  const nativeBefore = JSON.stringify(native);
  const nativeHtml = dom.window.renderResponse(native);
  assert.match(nativeHtml, /NATIVE_RESPONSE_READY/);
  assert.match(nativeHtml, /native reasoning/);
  assert.match(nativeHtml, /native-call/);
  assert.doesNotMatch(nativeHtml, /没有可展示/);
  assert.equal(JSON.stringify(native), nativeBefore);
  native.sse.snapshot = { content:[{ type:'text', text:'EXISTING_SNAPSHOT' }] };
  assert.match(dom.window.renderResponse(native), /EXISTING_SNAPSHOT/);
  assert.doesNotMatch(dom.window.renderResponse(native), /NATIVE_RESPONSE_READY/);
  pass('native assembled Responses body renders text reasoning and tools without rewriting evidence or overriding snapshots');
  const chat = trace({ messages:[] });
  chat.response.body = { choices:[{ message:{ role:'assistant', content:'CHOICE_ALPHA' } },{ message:{ role:'assistant', content:'CHOICE_BETA' } }] };
  assert.match(dom.window.renderResponse(chat), /CHOICE_ALPHA/);
  assert.match(dom.window.renderResponse(chat), /CHOICE_BETA/);
  assert.match(dom.window.renderResponse(chat), /候选/);
  pass('native Chat bodies retain separate answer choices');
  const incomplete = trace({ input:'fixture' });
  incomplete.response.body = { status:'incomplete', incomplete_details:{ reason:'max_output_tokens' }, output:[{ type:'message', role:'assistant', content:[{ type:'output_text', text:'PARTIAL_NATIVE' }] }] };
  assert.match(dom.window.renderResponse(incomplete), /响应未完整结束/);
  assert.match(dom.window.renderResponse(incomplete), /PARTIAL_NATIVE/);
  const anthropic = trace({ messages:[] });
  anthropic.response.body = { role:'assistant', content:[{ type:'text', text:'MESSAGES_NATIVE' },{ type:'tool_use', id:'messages-call', name:'lookup', input:{} }] };
  assert.match(dom.window.renderResponse(anthropic), /MESSAGES_NATIVE/);
  assert.match(dom.window.renderResponse(anthropic), /messages-call/);
  const empty = trace({ input:'fixture' });
  empty.response.body = { output:[] };
  empty.sse = { events:[{ event:'response.completed', data:'{}' }] };
  assert.match(dom.window.renderResponse(empty), /没有可展示/);
  pass('native incomplete Responses and Messages remain readable while empty output stays empty');
  const cancelled = trace({input:'Count in an isolated thread'});
  cancelled.error = '客户端断开或上游流中断，记录为未完成';
  cancelled.response.protocolEnded = false;
  cancelled.sse = {events:[
    {event:'response.output_text.delta',data:JSON.stringify({type:'response.output_text.delta',output_index:0,content_index:0,delta:'PARTIAL_'})},
    {event:'response.output_text.delta',data:JSON.stringify({type:'response.output_text.delta',output_index:0,content_index:0,delta:'CANCELLED'})}
  ]};
  const evidence = JSON.stringify(cancelled);
  assert.match(dom.window.renderResponse(cancelled), /PARTIAL_CANCELLED/);
  assert.match(dom.window.renderResponse(cancelled), /响应未完整结束/);
  assert.equal(JSON.stringify(cancelled), evidence);
  cancelled.response.protocolEnded = true;
  assert.doesNotMatch(dom.window.renderResponse(cancelled), /PARTIAL_CANCELLED/);
  pass('cancelled Responses show only actually received text deltas with an incomplete label and leave raw evidence unchanged');
  assert.equal(dom.window.railMode(), 'full');
  dom.window.innerWidth = 400;
  dom.window.applyResponsiveRail();
  assert.equal(dom.window.railMode(), 'mini');
  dom.window.innerWidth = 1280;
  dom.window.applyResponsiveRail();
  assert.equal(dom.window.railMode(), 'full');
  dom.window.setRailMode('mini');
  dom.window.applyResponsiveRail();
  assert.equal(dom.window.railMode(), 'mini');
  dom.window.setRailMode('full');
  dom.window.innerWidth = 400;
  dom.window.applyResponsiveRail();
  assert.equal(dom.window.railMode(), 'full');
  pass('narrow windows default to the number rail and resizing preserves an explicit rail choice');
  const environment = '<environment_context>\n<cwd>/workspace/context</cwd>\n<shell>zsh</shell>\n<current_date>2026-10-15</current_date>\n<timezone>Asia/Shanghai</timezone>\n<filesystem><workspace_roots><root>/workspace/context</root></workspace_roots><permission_profile type="disabled"><file_system type="unrestricted" /></permission_profile></filesystem>\n</environment_context>';
  for (const value of [environment, environment.replace('<file_system type="unrestricted" />', '<file_system type="unrestricted"></file_system>')]) {
    const body = { input:[{ type:'message', role:'user', content:[{ type:'input_text', text:value }] }] };
    const before = JSON.stringify(body);
    const rendered = dom.window.document.createElement('div');
    rendered.innerHTML = dom.window.renderMessages(messages(body));
    assert.equal(rendered.querySelectorAll('.env-context').length, 1);
    assert.match(rendered.querySelector('.env-facts').textContent, /\/workspace\/context/);
    assert.match(rendered.querySelector('.env-file').textContent, /disabled unrestricted/);
    assert.equal(JSON.stringify(body), before, 'environment cards never rewrite the captured request');
  }
  const unknownEnvironment = environment.replace('<file_system type="unrestricted" />', '<file_system type="unrestricted" future="preserve" />');
  const fallback = dom.window.document.createElement('div');
  fallback.innerHTML = dom.window.renderTextRich(unknownEnvironment);
  assert.equal(fallback.querySelector('.env-context'), null);
  assert.match(fallback.textContent, /future="preserve"/);
  const fencedEnvironment = dom.window.document.createElement('div');
  fencedEnvironment.innerHTML = dom.window.renderTextRich('```xml\n' + environment + '\n```');
  assert.equal(fencedEnvironment.querySelector('.env-context'), null, 'code examples remain code');
  pass('paired and self-closing filesystem tags render environment cards; unknown attributes and fenced examples preserve raw text');
  const eventSources = [];
  const reconnects = new Map();
  const oldSetTimeout = dom.window.setTimeout;
  const oldClearTimeout = dom.window.clearTimeout;
  dom.window.setTimeout = callback => { const id = reconnects.size + 1; reconnects.set(id, callback); return id; };
  dom.window.clearTimeout = id => reconnects.delete(id);
  dom.window.EventSource = class {
    constructor(url) { this.url = url; this.closed = false; eventSources.push(this); }
    close() { this.closed = true; }
    addEventListener() {}
  };
  dom.window.dispatchEvent(new dom.window.PageTransitionEvent('pagehide'));
  dom.window.dispatchEvent(new dom.window.PageTransitionEvent('pageshow', { persisted:true }));
  assert.equal(eventSources.length, 0, 'restoring a static viewer does not start live capture');
  dom.window.connectEvents();
  assert.equal(eventSources.length, 1);
  eventSources[0].onerror();
  assert.equal(reconnects.size, 1);
  dom.window.__xwxTraceDispose();
  assert.equal(reconnects.size, 0, 'closing a viewer cancels its pending reconnection');
  dom.window.connectEvents();
  assert.equal(eventSources.length, 1, 'a late state response cannot reconnect a closed viewer');
  dom.window.dispatchEvent(new dom.window.PageTransitionEvent('pageshow', { persisted:true }));
  assert.equal(eventSources.length, 2, 'a restored page creates one fresh subscription');
  dom.window.connectEvents();
  assert.equal(eventSources[1].closed, true, 'duplicate initialization releases the prior SSE slot');
  dom.window.dispatchEvent(new dom.window.PageTransitionEvent('pagehide'));
  assert.equal(eventSources[2].closed, true);
  eventSources[2].onerror();
  assert.equal(reconnects.size, 0, 'a closed EventSource does not schedule another connection');
  dom.window.setTimeout = oldSetTimeout;
  dom.window.clearTimeout = oldClearTimeout;
  pass('viewer disposal closes SSE and cancels retries; page restoration reconnects once and late responses remain stopped');
  const heavyInput = Array.from({length:435},(_,index) => ({role:index%2?'assistant':'user',content:[{type:'input_text',text:'History '+index+'\n'+('history line\n'.repeat(150))}]}));
  const heavyTrace = {id:'heavy-detail',sessionId:'heavy-session',source:'codex-cli',startedAt:'2026-10-16T00:00:00Z',request:{method:'POST',model:'fixture',body:{input:heavyInput}},upstream:{requestBody:{input:heavyInput}},response:{statusCode:200,snapshot:{content:[{type:'text',text:'Latest answer'}]}},sse:{events:[{event:'response.output_text.delta',data:'{"delta":"event evidence"}'}]}};
  dom.window.applyState({sessions:[{id:'heavy-session',source:'codex-cli',traceCount:1,startedAt:heavyTrace.startedAt}],sessionTraces:{'heavy-session':[heavyTrace]},traces:[]});
  dom.window.eval("detailMode='read';delete sectionState.messages;delete sectionState.tools;delete sectionState.system;delete sectionState.sse");
  dom.window.gotoSession('heavy-session');
  const heavyDetail = dom.window.document.querySelector('#detail');
  for(const key of ['messages','tools','system']) assert.equal(heavyDetail.querySelector('[data-sec="'+key+'"] .sec-h').getAttribute('aria-expanded'),'false');
  assert.equal(heavyDetail.querySelectorAll('.view-raw *').length,0);
  assert.equal(heavyDetail.querySelectorAll('.msg').length,0);
  const deferredMessagesIndex=Number(heavyDetail.querySelector('[data-sec="messages"] [data-deferred-detail]').dataset.deferredDetail);
  heavyDetail.querySelector('[data-sec="messages"] .sec-h').click();
  assert.equal(dom.window.eval('deferredDetailBodies['+deferredMessagesIndex+']'),null,'the hydrated section releases its renderer closure');
  const firstCount = heavyDetail.querySelectorAll('.msg').length;
  assert.ok(firstCount > 0 && firstCount <= 24);
  assert.ok(heavyDetail.querySelectorAll('*').length < 10000);
  assert.equal(heavyDetail.querySelectorAll('.sse-row').length,0);
  assert.equal(heavyDetail.querySelector('[data-bfmt-pane="raw"] pre'),null);
  assert.equal(heavyDetail.querySelector('.message-history,.message-history-root'),null);
  assert.ok(heavyDetail.querySelector('.msg').textContent.includes('History 0'));
  dom.window.appendDetailScrollBody(heavyDetail.querySelector('.scroll-detail-next'));
  const loadedCount = heavyDetail.querySelectorAll('.msg').length;
  assert.ok(loadedCount > firstCount);
  const rawButton = heavyDetail.querySelector('[data-bfmt="raw"]');
  rawButton.click();
  assert.ok(rawButton.closest('.content-block').querySelector('[data-bfmt-pane="raw"]').textContent.includes('History 0'));
  heavyDetail.querySelector('[data-mode="raw"]').click();
  assert.equal(heavyDetail.querySelectorAll('.view-single *').length,0);
  assert.ok(heavyDetail.querySelector('[data-log-fold-path="upstream.requestBody"]'));
  heavyDetail.querySelector('[data-mode="read"]').click();
  assert.equal(heavyDetail.querySelectorAll('.msg').length,loadedCount);
  assert.ok(heavyDetail.querySelector('[data-bfmt-pane="raw"]').textContent.includes('History 0'));
  for(let i=0;heavyDetail.querySelector('.scroll-detail-next') && i<100;i++) dom.window.appendDetailScrollBody(heavyDetail.querySelector('.scroll-detail-next'));
  assert.equal(heavyDetail.querySelector('.scroll-detail-next'),null);
  const renderedMessages = Array.from(heavyDetail.querySelectorAll('.msg'));
  assert.equal(renderedMessages.length,heavyInput.length);
  renderedMessages.forEach((message,index) => assert.ok(message.textContent.includes('History '+index)));
  heavyDetail.querySelector('[data-sec="messages"] .sec-h').click();
  assert.equal(heavyDetail.querySelector('[data-sec="messages"] .sec-h').getAttribute('aria-expanded'),'false');
  heavyDetail.querySelector('[data-sec="messages"] .sec-h').click();
  assert.equal(heavyDetail.querySelectorAll('.msg').length,heavyInput.length);
  heavyDetail.querySelector('[data-sec="sse"] .sec-h').click();
  assert.ok(heavyDetail.querySelector('.sse-row').textContent.includes('event evidence'));
  pass('reading defaults fold only outer sections; scrolling reveals complete message history in source order and mode changes preserve loaded content and formats');

  const longText = 'Long text\n'+'A local line with **bold** and `code`.\n'.repeat(5000);
  const rich = dom.window.document.createElement('div');
  heavyDetail.append(rich);
  rich.innerHTML = dom.window.renderTextRich(longText);
  assert.ok(rich.querySelector('.scroll-detail-next'));
  assert.equal(rich.querySelector('details'),null);
  for(let i=0;rich.querySelector('.scroll-detail-next') && i<100;i++) dom.window.appendDetailScrollBody(rich.querySelector('.scroll-detail-next'));
  const complete = dom.window.document.createElement('div');complete.innerHTML = dom.window.renderTextRich(longText,true);
  assert.equal(rich.textContent,complete.textContent);
  assert.equal(rich.querySelectorAll('p').length,complete.querySelectorAll('p').length);
  const structured = '# Heading\n'+'line\n'.repeat(5000)+'```ts\n'+'const value = 1;\n'.repeat(3000)+'```\n<note>\n'+('nested text\n'.repeat(3000))+'</note>\n'+('1. list item\n'.repeat(3000))+'\nend';
  const chunks = Array.from(dom.window.richTextScrollChunks(structured));
  assert.equal(chunks.join(''),structured);
  complete.innerHTML = dom.window.renderTextRich(structured,true);
  rich.innerHTML = chunks.map(chunk => dom.window.renderTextRich(chunk,true)).join('');
  assert.equal(rich.textContent,complete.textContent);
  assert.equal(rich.querySelectorAll('pre').length,1);
  assert.equal(rich.querySelectorAll('ol').length,1);
  assert.equal(rich.querySelectorAll('.xml-fold').length,1);
  const foldSample = dom.window.document.createElement('div');
  foldSample.innerHTML = dom.window.renderTextRich(
    '<recommended_plugins>\n- Dropbox\n- Linear\n</recommended_plugins>\n'
    + '<permissions instructions>\nFilesystem sandboxing applies.\nApproval policy applies.\n</permissions instructions>\n'
    + '<codex_apps_client_time_context>\n<timezone>Asia/Shanghai</timezone>\n<current_date>2026-12-08</current_date>\n</codex_apps_client_time_context>\n'
    + '<note>\nShort note\n</note>'
  );
  const folds = Array.from(foldSample.querySelectorAll('.xml-fold'));
  assert.equal(folds.length, 4);
  assert.equal(folds[0].hasAttribute('open'), false, 'boilerplate XML blocks collapse by default');
  assert.equal(folds[1].hasAttribute('open'), false, 'space-separated <permissions instructions> parses and collapses');
  assert.equal(folds[1].querySelector('.xml-tag').textContent, '<permissions instructions>');
  assert.equal(folds[2].hasAttribute('open'), false, 'time context collapses by default');
  assert.equal(folds[2].querySelectorAll('.xml-fold').length, 0, 'single-line child tags do not nest fold blocks');
  assert.equal(folds[2].querySelectorAll('.xml-kv').length, 2, 'single-line child tags render as compact key-value rows');
  assert.equal(folds[3].hasAttribute('open'), true, 'short custom XML blocks stay open');
  const groupedSystem = dom.window.document.createElement('div');
  groupedSystem.innerHTML = dom.window.renderSystem(trace({
    instructions: 'Top instructions',
    input: [
      { role: 'developer', content: [{ type: 'input_text', text: 'Developer preamble.' }] },
      { role: 'developer', content: [
        { type: 'input_text', text: '<skills_instructions>\nSkill list\n</skills_instructions>' },
        { type: 'input_text', text: '<permissions instructions>\nSandbox rules\n</permissions instructions>' }
      ] }
    ]
  }));
  assert.equal(groupedSystem.querySelectorAll('.sysblk').length, 2, 'consecutive INPUT.DEVELOPER entries share one heading');
  assert.equal(groupedSystem.querySelectorAll('.sysblk')[1].querySelectorAll('.xml-fold').length, 2);
  assert.equal(groupedSystem.querySelectorAll('.xml-meta').length, 0, 'XML folds omit right-side line/char counts');
  const readClean = dom.window.document.createElement('div');
  readClean.innerHTML = dom.window.renderReadView({
    ...trace({ instructions: 'Inst', tools: [{ type: 'function', name: 'lookup', parameters: { type: 'object' } }], input: [{ role: 'user', content: 'hello' }] }),
    response: { statusCode: 200, body: { status: 'completed', output: [{ role: 'assistant', content: [{ type: 'output_text', text: 'ok' }] }] } },
    sse: { events: [{ event: 'response.completed', data: '{}' }] }
  });
  assert.equal(readClean.querySelectorAll('.sec-h .cnt').length, 0, 'normal sections omit right-side count/tool/segment labels');
  const timingHtml = dom.window.timingDetail({
    durationMs: 2400,
    timings: {},
    sse: {
      events: [
        { event: 'message_start', timestampMs: 300, json: { type: 'message_start' } },
        { event: 'content_block_delta', timestampMs: 850, json: { type: 'content_block_delta', delta: { type: 'thinking_delta', thinking: 'plan' } } },
        { event: 'content_block_delta', timestampMs: 1450, json: { type: 'content_block_delta', delta: { type: 'text_delta', text: 'ok' } } }
      ]
    }
  });
  assert.match(timingHtml, /首字.*850ms/);
  assert.match(timingHtml, /思考.*600ms/);
  assert.match(timingHtml, /生成.*950ms/);
  assert.equal(dom.window.responseBadge({ response: { statusCode: 200, body: { status: 'completed', output: [{ role: 'assistant', content: [{ type: 'output_text', text: 'ok' }] }] } } }), '');
  assert.equal(dom.window.responseBadge({ response: { statusCode: 200, body: { stop_reason: 'end_turn', content: [{ type: 'text', text: 'ok' }] } } }), '');
  assert.equal(dom.window.responseBadge({ response: { statusCode: 200, body: { stop_reason: 'max_tokens', content: [{ type: 'text', text: 'cut off' }] } } }), 'max_tokens');
  assert.equal(dom.window.responseBadge({ response: { statusCode: 502, body: { error: { message: 'boom' } } } }), '502');
  pass('XML folds parse multi-word tags, render single-line leaves flat, group consecutive System blocks, and Response hides routine completed badges');
  for(const prose of ['Synthetic performance response. '.repeat(35000),'汉字😀'.repeat(35000)]){
    const parts = Array.from(dom.window.richTextScrollChunks(prose));
    assert.ok(parts.length > 1);
    assert.equal(parts.join(''),prose);
    assert.ok(parts.every(part => part.length <= 24001 && !/[\uD800-\uDBFF]$/.test(part)));
    rich.innerHTML = dom.window.renderTextRich(prose);
    assert.ok(rich.querySelector('.scroll-detail-next'));
    assert.ok(rich.textContent.length < 33000,'initial prose layout stays bounded');
    for(let i=0;rich.querySelector('.scroll-detail-next') && i<100;i++) dom.window.appendDetailScrollBody(rich.querySelector('.scroll-detail-next'));
    assert.equal(rich.querySelector('.scroll-detail-next'),null);
    assert.equal(rich.textContent,prose,'all text becomes readable in exact source order');
  }
  for(const content of ['**formatted '.repeat(5000)+'end**','```\n'+'code '.repeat(20000)+'\n```','<note>\n'+'nested '.repeat(20000)+'\n</note>','1. '+'list '.repeat(20000)]){
    assert.deepEqual(Array.from(dom.window.richTextScrollChunks(content)),[content],'structured long content keeps its parser boundary');
  }
  pass('megabyte single-line prose loads progressively with exact text and intact Unicode, while Markdown/XML structures keep their boundaries');
  const toolHtml = dom.window.renderTools(trace({tools:[{type:'function',function:{name:'lookup',parameters:{type:'object',properties:{query:{type:'string'}}}}},{type:'namespace',name:'group',tools:[{type:'function',name:'child',parameters:{type:'object'}}]}]}));
  rich.innerHTML=toolHtml;
  assert.equal(rich.querySelectorAll('.tool-block:not(.open),.cw[aria-hidden="true"],details:not([open])').length,0);
  pass('long plaintext streams without an inner disclosure, preserving every line, Markdown fence, XML card and list; tool contents start open');
  // Search regressions: static mode merges restoredDetailTrace + system + response + upstream + provider;
  // live mode queries /api/session/:id/search across unloaded summaryOnly turns and jumps cleanly on click.
  const summaryStub = { id: 'search-t1', sessionId: 'search-s', turn: 1, startedAt: '2026-12-08T10:00:00Z', summaryOnly: true, request: { model: 'claude-opus-4-6' }, response: { statusCode: 200 } };
  const fullRestored = {
    id: 'search-t1', sessionId: 'search-s', turn: 1, startedAt: '2026-12-08T10:00:00Z', provider: 'kiro',
    request: { method: 'POST', path: '/v1/responses', model: 'claude-opus-4-6', body: { instructions: 'SystemKiroToken', input: [{ role: 'user', content: 'hi' }] } },
    response: { statusCode: 200, body: { output: [{ role: 'assistant', content: [{ type: 'output_text', text: 'ReplyFromKiro' }] }] } },
    upstream: { transport: 'kiro-create-response' }
  };
  dom.window.applyState({ sessions: [{ id: 'search-s', source: 'codex-cli', traceCount: 1, startedAt: '2026-12-08T10:00:00Z' }], sessionTraces: { 'search-s': [summaryStub] }, traces: [] });
  dom.window.gotoSession('search-s');
  dom.window.eval('restoredDetailTrace = ' + JSON.stringify(fullRestored));
  dom.window.openSearch();
  dom.window.document.querySelector('#globalSearch').value = 'ReplyFromKiro';
  dom.window.renderGlobalSearch();
  assert.match(dom.window.document.querySelector('#searchBody').textContent, /ReplyFromKiro/);
  dom.window.document.querySelector('#globalSearch').value = 'SystemKiroToken';
  dom.window.renderGlobalSearch();
  assert.match(dom.window.document.querySelector('#searchBody').textContent, /system/i);
  dom.window.document.querySelector('#globalSearch').value = 'kiro-create-response';
  dom.window.renderGlobalSearch();
  assert.match(dom.window.document.querySelector('#searchBody').textContent, /upstream/i);
  dom.window.closeSearch();
  // Live mode full-session search API & cross-window jump
  const liveSearchRequests = [];
  const liveSessionState = {
    sessions: [{ id: 'live-search', source: 'codex-cli', traceCount: 250, startedAt: '2026-12-08T10:00:00Z' }],
    traces: []
  };
  const liveSearchDom = new JSDOM(renderTapViewerHtml({ mode: 'live', state: liveSessionState }), {
    url: 'http://127.0.0.1/', runScripts: 'dangerously', pretendToBeVisual: true, virtualConsole,
    beforeParse(window) {
      window.TextDecoder = TextDecoder;
      window.CSS = { escape: value => String(value) };
      window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
      window.EventSource = class { addEventListener() {} close() {} };
      window.fetch = async url => {
        const u = String(url);
        liveSearchRequests.push(u);
        if (u.startsWith('api/session/live-search/search?')) {
          return {
            ok: true, status: 200,
            json: async () => ({
              id: 'live-search', query: 'kiro', truncated: false, total: 250,
              hits: [{ id: 'turn-12', turn: 12, mainOrdinal: 12, section: 'upstream', snippet: 'transport: kiro-create-response' }]
            })
          };
        }
        if (u.startsWith('api/session/live-search?') && u.includes('requestId=turn-12')) {
          return {
            ok: true, status: 200,
            json: async () => ({
              id: 'live-search', offset: 11, limit: 1, total: 250, hasMoreBefore: true, hasMoreAfter: true,
              traces: [{ id: 'turn-12', sessionId: 'live-search', turn: 12, mainOrdinal: 12, startedAt: '2026-12-08T10:01:00Z', request: { model: 'claude-opus-4-6', body: { input: 'old turn' } }, response: { statusCode: 200, body: { output: [{ role: 'assistant', content: [{ type: 'output_text', text: 'found old turn' }] }] } } }]
            })
          };
        }
        if (u.startsWith('api/session/live-search?')) {
          return {
            ok: true, status: 200,
            json: async () => ({
              id: 'live-search', offset: 249, limit: 200, total: 250, hasMoreBefore: true, hasMoreAfter: false,
              traces: [{ id: 'turn-250', sessionId: 'live-search', turn: 250, mainOrdinal: 250, summaryOnly: true, startedAt: '2026-12-08T10:10:00Z', request: { model: 'claude-opus-4-6' }, response: { statusCode: 200 } }]
            })
          };
        }
        if (u === 'api/prices') return { ok: true, status: 200, json: async () => ({ rules: [] }) };
        return { ok: true, status: 200, json: async () => (u === 'api/theme' ? {} : liveSessionState) };
      };
    }
  });
  try {
    await new Promise(resolve => setTimeout(resolve, 20));
    liveSearchDom.window.gotoSession('live-search');
    await new Promise(resolve => setTimeout(resolve, 20));
    liveSearchDom.window.openSearch();
    liveSearchDom.window.document.querySelector('#globalSearch').value = 'kiro';
    liveSearchDom.window.renderGlobalSearch();
    await new Promise(resolve => setTimeout(resolve, 20));
    assert.ok(liveSearchRequests.some(u => u.includes('api/session/live-search/search?q=kiro')), 'live search queries backend full-session search API');
    const hitNode = liveSearchDom.window.document.querySelector('#searchBody .search-result[data-id="turn-12"]');
    assert.ok(hitNode, 'backend hit renders inside search modal');
    assert.match(hitNode.textContent, /upstream/);
    hitNode.click();
    await new Promise(resolve => setTimeout(resolve, 40));
    assert.equal(liveSearchDom.window.currentTrace().id, 'turn-12', 'clicking a hit outside the loaded rail window fetches and selects that request');
  } finally { liveSearchDom.window.__xwxTraceDispose?.(); liveSearchDom.window.close(); }
  pass('Trace search includes restoredDetailTrace, system, response, upstream, and queries full-session backend search with cross-window jump in live mode');
  assert.equal(errors.length, 0, errors.join('\n'));
  console.log(JSON.stringify({ passed: true, checks }));
} finally { dom.window.close(); }
