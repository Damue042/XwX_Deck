import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import esbuild from 'esbuild';
import { JSDOM } from 'jsdom';

const dom = new JSDOM('<!doctype html><div id="root"></div>', { url: 'https://xwxdeck.test/' });
for (const name of ['window','document','navigator','HTMLElement','HTMLInputElement','HTMLButtonElement','Element','Node','DocumentFragment','ShadowRoot','MutationObserver','Event','CustomEvent','MouseEvent','localStorage']) {
  Object.defineProperty(globalThis, name, { configurable: true, value: name === 'window' ? dom.window : dom.window[name] });
}
globalThis.getComputedStyle = dom.window.getComputedStyle.bind(dom.window);
globalThis.requestAnimationFrame = dom.window.requestAnimationFrame = callback => setTimeout(() => callback(performance.now()), 0);
globalThis.cancelAnimationFrame = dom.window.cancelAnimationFrame = clearTimeout;
globalThis.ResizeObserver = dom.window.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} };
globalThis.PointerEvent = dom.window.PointerEvent = dom.window.MouseEvent;
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
dom.window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
const { default: React, act } = await import('react'), { createRoot } = await import('react-dom/client');
const profile = id => ({ id, name: '同名配置', sources: ['/source-' + id], target: '/target-' + id, targets: { claude: true, codex: true } });
let saved = { version: 5, activeProfileId: 'a', profiles: [profile('a'),profile('b')] }, notify, choose = [], failSave = false, holdPreview = false, releasePreview;
saved.defaultModelMapping = { defaultReasoningEffort: 'high', rules: [{ source: 'opus', target: 'previous-model' }, { source: 'haiku', target: 'inherit' }] };
const saves = [], notices = [], previews = [], checks = [], confirmations=[];
const preview = id => ({ profileId: id, add: 1, update: 0, remove: 0, unchanged: 0, blocked: 0, skipped: 0, conflicts: 0, entries: [], ready: true });
const bridge = { syncConfig: structuredClone(saved), patch(patch) { Object.assign(bridge, patch); notify?.(); }, api: {
  async saveSyncConfig(config) { saves.push(structuredClone(config)); if (failSave) { failSave = false; throw Error('synthetic failure'); } saved = structuredClone(config); return structuredClone(saved); },
  async previewConfigSync(config) { previews.push(structuredClone(config)); if(holdPreview && config.profiles)return new Promise(resolve=>{releasePreview=resolve;});return preview(config.activeProfileId ?? config.profileId); },
  async chooseDirectory() { return choose.shift(); }, async discoverConfigSyncWorkspace() { return undefined; },
  async runConfigSync({profileId}) { return { status: 'completed', completed: 1, failed: 0, issues: [], preview: preview(profileId) }; },
} };
bridge.providers = { active: { codex: 'selected', claude: 'other' }, connections: [
  { id: 'other', adapter: 'responses' }, { id: 'additional', adapter: 'auto' }, { id: 'selected', adapter: 'auto' }
] };
const catalogReads = [];
let resolveFreshCatalog;
bridge.api.fetchProviderModels = async ({ providerId, refresh }) => {
  catalogReads.push([providerId, refresh]);
  if (refresh) return new Promise(resolve => { resolveFreshCatalog = resolve; });
  return [{ id: 'cached-model', vendor: 'OpenAI', clients: ['codex'] }];
};
globalThis.__syncDraftFixture = { bridge, toast: (...args) => notices.push(args),confirm:input=>{confirmations.push(input);return true;} };
const rootPath = resolve(import.meta.dirname,'../..'), entry = resolve(rootPath,'src/renderer/edition/tools/SyncPage.tsx');
const bundle = await esbuild.build({entryPoints:[entry],bundle:true,platform:'node',format:'cjs',write:false,alias:{'@':resolve(rootPath,'src/renderer')},external:['react','react/*','react-dom','react-dom/*'],plugins:[{name:'sync-bridge-fixture',setup(build){
  build.onResolve({filter:/^(?:@\/(bridge\/store|lib\/toast|components\/ui\/confirm-dialog)|\.\/confirm-dialog)$/}, args=>({path:args.path,namespace:'fixture'}));
  build.onLoad({filter:/.*/,namespace:'fixture'}, args=>({loader:'js',contents:args.path.endsWith('/store') ? 'export const useBridge=()=>globalThis.__syncDraftFixture.bridge;' : args.path.endsWith('/toast') ? 'export const showToast=(...args)=>globalThis.__syncDraftFixture.toast(...args);export const showErrorToast=showToast;' : 'export const useConfirm=()=>async input=>globalThis.__syncDraftFixture.confirm(input);'}));
}}]});
const compiled={exports:{}};new Function('require','module','exports',bundle.outputFiles[0].text)(createRequire(resolve(rootPath,'package.json')),compiled,compiled.exports);
const root=createRoot(document.getElementById('root')), {SyncPage}=compiled.exports;
function Harness(){const [,update]=React.useReducer(value=>value+1,0);notify=update;return React.createElement(SyncPage,{active:true});}
const el=id=>document.getElementById(id), tabs=()=>[...document.querySelectorAll('#profileSeg [role="tab"]')], selected=()=>tabs().find(tab=>tab.getAttribute('aria-selected')==='true');
async function click(node){assert.ok(node);await act(async()=>node.click());}
async function name(value){await act(async()=>{Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(el('pfName'),value);el('pfName').dispatchEvent(new Event('input',{bubbles:true}));});}
const pass=label=>{checks.push(label);console.log('PASS '+label);};
try{
  await act(async()=>root.render(React.createElement(Harness)));
  await click(document.querySelector('[aria-label="同步设置"]'));
  assert.equal(document.querySelector('.sync-settings-line h3 + .sync-settings-reset').previousElementSibling.textContent, '模型映射');
  assert.deepEqual(catalogReads, [['selected', false], ['selected', true]]);
  const targetPicker = () => document.querySelector('[aria-label="目标模型 1"]');
  assert.equal(targetPicker().textContent, 'previous-model');
  await click(targetPicker());
  const options = () => [...document.querySelectorAll('[role="option"]')];
  assert.deepEqual(options().map(option => option.textContent), ['cached-model', '手动输入']);
  const model = { id: 'Example/Chat-V2', vendor: 'OpenAI', clients: ['codex'] };
  await act(async () => resolveFreshCatalog([model, { ...model, id: 'retired', runtimeRetired: true },
    { ...model, id: 'text-embedding-v3' }, { ...model, id: 'excel-only', clients: ['excel'] }]));
  assert.deepEqual(options().map(option => option.textContent), [model.id, '手动输入']);
  const chooseModel = choice => act(async () => {
    const down = new MouseEvent('pointerdown', { bubbles: true, button: 0, buttons: 1 });
    Object.defineProperty(down, 'pointerType', { value: 'mouse' });
    choice.dispatchEvent(down);
    choice.click();
  });
  await chooseModel(options()[0]);
  assert.equal(saved.modelMapping.rules[0].target, model.id);
  await click(document.querySelector('[aria-label="关闭同步设置"]'));
  await click(document.querySelector('[aria-label="同步设置"]'));
  assert.equal(targetPicker().textContent, model.id);
  const legacyPicker = document.querySelector('[aria-label="目标模型 2"]');
  assert.equal(legacyPicker.textContent, '选择目标模型');
  assert.equal(saved.modelMapping.rules[1].target, 'inherit');
  await click(legacyPicker);
  await chooseModel(options().at(-1));
  const manual = document.querySelector('[aria-label="手动输入目标模型 2"]');
  assert.equal(document.activeElement, manual);
  assert.equal(manual.value, '');
  const manualModel = 'Custom/Chat-V3';
  const beforeManual = saves.length;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(manual, '  ' + manualModel + '  ');
    manual.dispatchEvent(new Event('input', { bubbles: true }));
  });
  assert.equal(saves.length, beforeManual);
  await act(async () => manual.dispatchEvent(new window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
  assert.equal(saved.modelMapping.rules[1].target, manualModel);
  await click(document.querySelector('[aria-label="关闭同步设置"]'));
  await click(document.querySelector('[aria-label="同步设置"]'));
  assert.equal(document.querySelector('[aria-label="目标模型 2"]').textContent, manualModel);
  pass('manual model commits only on confirmation, replaces a legacy rule and persists when reopening');
  await click(document.querySelector('.sync-settings-reset'));
  await click(document.querySelector('[aria-label="关闭同步设置"]'));
  assert.equal(saved.modelMapping, undefined);
  pass('mapping uses the selected Codex service, refreshes selectable IDs, and preserves, saves and resets the chosen model');
  const initialPreviews=previews.length;
  await click(tabs()[0]);
  await act(async()=>{await new Promise(resolve=>setTimeout(resolve,200));});
  assert.equal(previews.length,initialPreviews);
  await name('A 草稿');
  await act(async()=>{await new Promise(resolve=>setTimeout(resolve,200));});
  assert.equal(previews.length,initialPreviews);
  pass('opening an unchanged profile or editing only its name reuses the main preview without another full scan');
  const beforePathEdits=previews.length;
  choose.push('/source-a-chosen','/target-a-chosen');
  await click(document.querySelector('[data-src-choose="0"]'));await click(el('pfDstChoose'));
  await act(async()=>{await new Promise(resolve=>setTimeout(resolve,200));});
  assert.equal(previews.length,beforePathEdits);
  pass('editing source and target paths keeps the draft without a redundant source-detail scan');
  await click(tabs()[1]);assert.equal(el('pfName').value,'同名配置');await name('B 草稿');
  await click(tabs()[0]);assert.equal(el('pfName').value,'A 草稿');assert.equal(document.querySelector('[data-src-choose="0"]').title,'/source-a-chosen');assert.equal(el('pfDstChoose').title,'/target-a-chosen');
  assert.deepEqual(saved.profiles,[profile('a'),profile('b')]);
  pass('same-name profiles retain independent name, source and target drafts across actual tab clicks without saving them');
  const normalPreview = bridge.api.previewConfigSync;
  for (const error of [
    '来源目录不存在：E:\\workspace\\Client\\example\\AICodingConfig',
    { message: '来源目录不存在：E:\\workspace\\Client\\example\\AICodingConfig' },
    Error('来源目录不存在：E:\\workspace\\Client\\example\\AICodingConfig\ntechnical stack'),
  ]) {
    bridge.api.previewConfigSync = async () => { throw error; };
    await click(el('refreshSyncBtn'));
    assert.equal(document.querySelector('.sum-main').textContent,'无法比较');
    assert.match(el('syncDetail').textContent,/来源目录不存在：E:\\workspace\\Client\\example\\AICodingConfig/);
    assert.ok(!el('syncDetail').textContent.includes('technical stack'));
    assert.equal(el('pfName').value,'A 草稿');
    assert.equal(el('refreshSyncBtn').disabled,false);
    assert.equal(el('runSyncBtn').disabled,true);
  }
  await click(el('pfCancel'));
  const checkDirectories = [...el('syncDetail').querySelectorAll('button')].find(button=>button.textContent==='检查目录');
  await click(checkDirectories);
  assert.equal(el('profileForm').dataset.open,'true');
  assert.equal(document.querySelector('[data-src-choose="0"]').title,'/source-a');
  await name('A 草稿');
  choose.push('/source-a-chosen','/target-a-chosen');
  await click(document.querySelector('[data-src-choose="0"]'));await click(el('pfDstChoose'));
  bridge.api.previewConfigSync = normalPreview;
  await click(el('refreshSyncBtn'));
  assert.equal(el('syncPending').textContent,'1');
  assert.equal(el('syncDetail'),null);
  pass('native string, message objects and JavaScript errors retain the missing directory; checking paths opens the form and retry restores comparison');
  await click(el('pfSave'));assert.equal(saved.profiles[0].name,'A 草稿');assert.equal(saved.profiles[1].name,'同名配置');
  await click(tabs()[1]);assert.equal(el('pfName').value,'B 草稿');await click(el('pfCancel'));await click(selected());assert.equal(el('pfName').value,'同名配置');
  pass('save commits only the selected draft; explicit cancel discards only its own edits');
  await click(el('addProfile'));await name('新增但未保存');const count=tabs().length, newId=previews.findLast(config=>config.profiles?.length===3).activeProfileId;
  const beforeToggle=saves.length;await click(document.querySelector('[data-target="codex"]'));assert.equal(saves.length,beforeToggle);assert.equal(document.querySelector('[data-target="codex"]').getAttribute('aria-checked'),'false');
  assert.equal(document.querySelector('[data-target="antigravity"]').getAttribute('aria-checked'),'false');
  await click(document.querySelector('[data-target="antigravity"]'));assert.equal(saves.length,beforeToggle);assert.equal(document.querySelector('[data-target="antigravity"]').getAttribute('aria-checked'),'true');
  await click(tabs()[0]);await name('A 再次保存');await click(el('pfSave'));assert.equal(saved.profiles.length,2);
  await click(el('addProfile'));assert.equal(tabs().length,count);assert.equal(el('pfName').value,'新增但未保存');assert.equal(document.querySelector('[data-target="codex"]').getAttribute('aria-checked'),'false');
  assert.equal(previews.findLast(config=>config.profiles?.length===3).activeProfileId,newId);
  await click(tabs()[1]);await click(el('addProfile'));assert.equal(tabs().length,count);await click(el('pfCancel'));assert.equal(tabs().length,2);assert.equal(saved.profiles.length,2);assert.equal(selected().textContent.trim(),'同名配置');
  pass('new configuration remains local across switches, toggles and other saves; add reopens it and cancel removes only that pending profile');
  await click(el('addProfile'));await name('重试的新配置');failSave=true;await click(el('pfSave'));assert.equal(saved.profiles.length,2);assert.equal(el('pfName').value,'重试的新配置');assert.equal(el('profileForm').dataset.open,'true');assert.equal(el('pfSave').disabled,false);
  assert.equal(notices.at(-1)[0],'无法保存同步配置');assert.equal(notices.at(-1)[1].message,'synthetic failure','the actual save failure is passed to shared detailed feedback');
  await click(el('pfSave'));assert.equal(saved.profiles.length,3);assert.equal(saved.profiles.filter(p=>p.name==='重试的新配置').length,1);assert.equal(el('profileForm').dataset.open,'false');
  pass('failed save retains an editable new draft and retry creates exactly one stable configuration');
  await click(tabs()[0]);await name('切换失败仍保留');failSave=true;await click(tabs()[1]);assert.equal(selected().textContent.trim(),'同名配置');await click(tabs()[0]);assert.equal(el('pfName').value,'切换失败仍保留');
  pass('failed selection persistence keeps the latest displayed selection and both drafts available for continuation');
  await click(el('addProfile'));await name('同步时不应导入');await click(tabs()[0]);await click(el('runSyncBtn'));assert.equal(saved.profiles.length,3);await click(el('addProfile'));assert.equal(el('pfName').value,'同步时不应导入');
  pass('running another profile does not implicitly import the pending new configuration');
  await click(el('pfCancel'));holdPreview=true;await click(el('addProfile'));assert.equal(typeof releasePreview,'function');await click(el('pfCancel'));
  await act(async()=>releasePreview({...preview('cancelled-new-profile'),add:99}));assert.equal(el('syncPending').textContent,'1');holdPreview=false;
  pass('late preview of a cancelled new configuration cannot replace the returned profile summary');
  const fileEntries = [
    { kind: 'update', resource: 'instructions', relativePath: 'AGENTS.md', targetPath: '/target-a/AGENTS.md' },
    { kind: 'update', resource: 'instructions', relativePath: 'AGENTS.md', targetPath: '/target-b/AGENTS.md', resolvable: true },
    { kind: 'remove', resource: 'skills', relativePath: 'old/SKILL.md', targetPath: '/target-a/old/SKILL.md' },
  ];
  const conflictPreview = {...preview(saved.activeProfileId), add:0, update:2, remove:1, conflicts:0, resolvable:1, entries:fileEntries};
  let runRequest, releaseRun,rejectRun,progressSnapshot,runCount=0;
  bridge.api.previewConfigSync = async () => structuredClone(conflictPreview);
  bridge.api.runConfigSync = async input => {runRequest=input;runCount++;return new Promise((resolve,reject)=>{releaseRun=resolve;rejectRun=reject;});};
  bridge.api.getConfigSyncProgress = async () => progressSnapshot;
  await click(el('refreshSyncBtn'));
  const primary = el('resolveSyncBtn');
  assert.equal(el('runSyncBtn'),null);
  assert.match(primary.className,/danger/);assert.equal(primary.textContent,'自动处理');
  const confirmationCount=confirmations.length;
  await click(primary);
  assert.equal(runRequest.forceResolve,undefined);assert.equal(runCount,1);
  assert.equal(confirmations.length,confirmationCount);
  assert.equal(document.querySelectorAll('[data-sync-state="preparing"]').length,0);
  assert.equal(primary.getAttribute('aria-disabled'),'true');
  await act(async()=>rejectRun(Error('permission denied')));
  assert.equal(el('runSyncBtn') === primary,true);
  assert.equal(primary.disabled,false);
  assert.match(primary.className,/danger/);assert.equal(primary.textContent,'重试同步');
  assert.equal(document.querySelectorAll('#previewList .preview-item').length,3);
  pass('one red four-character automatic action starts a real forced sync without another confirmation and remains retryable on failure');
  await click(primary);
  assert.equal(runRequest.forceResolve,undefined);assert.equal(runCount,2);
  progressSnapshot={progressId:'previous-operation',profileId:saved.activeProfileId,phase:'writing',completed:3,total:3,entries:Object.fromEntries(fileEntries.map(entry=>[entry.targetPath,'processed']))};
  const poll = async () => act(async()=>{await new Promise(resolve=>setTimeout(resolve,300));});
  await poll();
  assert.equal(document.querySelectorAll('[data-sync-state]').length,0);
  progressSnapshot={...progressSnapshot,progressId:runRequest.progressId,completed:2,entries:{'/target-a/AGENTS.md':'processed','/target-b/AGENTS.md':'failed','/target-a/old/SKILL.md':'processing'}};
  await poll();
  assert.equal(document.querySelectorAll('[data-sync-state="processed"]').length,1);
  assert.equal(document.querySelectorAll('[data-sync-state="failed"]').length,1);
  assert.equal(document.querySelectorAll('[data-sync-state="processing"]').length,1);
  assert.equal(document.querySelector('[data-sync-state="failed"] .pv-kind').textContent,'未完成');
  assert.equal(document.querySelector('[data-sync-state="processed"] .pv-kind').textContent,'已处理');
  pass('file feedback uses the current operation and full target paths; identical relative names and failures cannot become false successes');
  progressSnapshot={...progressSnapshot,phase:'checking',completed:3,entries:{...progressSnapshot.entries,'/target-a/old/SKILL.md':'processed'}};
  await poll();
  assert.equal(document.querySelector('[role="progressbar"]').getAttribute('aria-valuenow'),'100');
  assert.equal(primary.textContent,'正在复查…');
  const failedPreview={...conflictPreview,update:0,remove:0,conflicts:0,resolvable:0,blocked:1,entries:[{kind:'blocked',resource:'instructions',relativePath:'AGENTS.md',targetPath:'/target-b/AGENTS.md',detail:'permission denied',resolvable:false}]};
  await act(async()=>releaseRun({status:'partial',completed:2,failed:1,issues:[{targetPath:'/target-b/AGENTS.md',message:'permission denied'}],preview:failedPreview}));
  assert.equal(document.querySelector('[role="progressbar"]'),null);
  assert.equal(document.querySelectorAll('[data-sync-state]').length,0);
  assert.equal(el('runSyncBtn'),primary);assert.equal(primary.disabled,false);
  assert.equal(primary.textContent,'重试同步');assert.match(primary.className,/danger/);
  assert.ok(document.querySelector('.sum-main').textContent.includes('项未完成'));
  assert.ok(!document.querySelector('.sync-bar').textContent.includes('手动'));
  assert.equal(notices.at(-1)[1],'info');assert.ok(notices.at(-1)[0].includes('1 项未完成'));
  pass('actual unfinished errors keep the same enabled red four-character retry action even when no ordinary writes are pending');
  await click(primary);assert.equal(runCount,3);
  await act(async()=>releaseRun({status:'completed',completed:1,failed:0,issues:[],preview:{...failedPreview,blocked:0,entries:[]}}));
  assert.ok(!primary.classList.contains('danger'));assert.equal(primary.disabled,true);
  assert.equal(confirmations.length,confirmationCount);
  pass('retry executes the operation and clears error styling only after the returned result completes');
  bridge.api.previewConfigSync=async()=>preview(saved.activeProfileId);
  bridge.api.runConfigSync=async()=>{throw Error('cannot create backup: permission denied');};
  await click(el('refreshSyncBtn'));await click(el('runSyncBtn'));
  assert.equal(el('runSyncBtn').textContent,'重试同步');assert.equal(el('runSyncBtn').disabled,false);assert.ok(el('runSyncBtn').classList.contains('danger'));
  assert.ok(notices.at(-1)[0].includes('permission denied'));assert.equal(notices.at(-1)[1],'error');
  bridge.api.runConfigSync=async()=>({status:'completed',completed:0,failed:0,issues:[],preview:{...preview(saved.activeProfileId),add:0}});
  await click(el('runSyncBtn'));assert.ok(!el('runSyncBtn').classList.contains('danger'));
  pass('an actual RPC failure also keeps a red four-character retry action and its real error without claiming any file completed');
  await click(el('addProfile'));
  bridge.api.discoverConfigSyncWorkspace = async () => ({
    workspaceRoot:'/workspace',clientRoot:'/workspace/Client',
    primarySource:'/workspace/Client/AICodingConfig',
  });
  choose.push('/workspace/Client');
  await click(document.querySelector('[data-src-choose="0"]'));
  assert.deepEqual([...document.querySelectorAll('[data-src-choose]')].map(button=>button.title),[
    '/workspace/Client/AICodingConfig',
  ]);
  bridge.api.discoverConfigSyncWorkspace = async () => undefined;
  choose.push('/explicit-extra-source');
  await click(el('srcAdd'));
  assert.equal(document.querySelectorAll('[data-src-choose]').length,2);
  assert.equal(document.querySelector('[data-src-choose="1"]').title,'/explicit-extra-source');
  await click(el('pfCancel'));
  pass('workspace discovery preserves the selected source and explicitly added sources');
  bridge.api.previewConfigSync = async input => preview(input.activeProfileId ?? input.profileId);
  for (const [written, expected] of [[0, '已清理 20 条历史记录'], [1, '已同步 1 项；已清理 20 条历史记录']]) {
    bridge.api.runConfigSync = async ({profileId}) => ({status:'completed',written,removed:0,adopted:0,forgotten:20,completed:written+20,failed:0,issues:[],preview:{...preview(profileId),warnings:0}});
    await click(el('refreshSyncBtn'));
    await click(el('runSyncBtn'));
    assert.equal(notices.at(-1)[0], expected);
    assert.equal(notices.at(-1)[1], 'success');
    assert.ok(!notices.at(-1)[0].includes('已同步 20 项'));
    assert.ok(!notices.at(-1)[0].includes('已同步 21 项'));
  }
  pass('metadata-only cleanup and mixed results report forgotten records separately from synchronized files');
  await click(selected());await name('标题保存验证');
  const headerSaves=saves.length;
  await click(selected());
  assert.equal(saves.length,headerSaves+1);
  assert.equal(saved.profiles.find(profile=>profile.id===saved.activeProfileId).name,'标题保存验证');
  assert.equal(el('profileForm').dataset.open,'false');
  await click(selected());assert.equal(el('profileForm').dataset.open,'true');
  assert.equal(el('pfName').value,'标题保存验证');
  await name('标题失败后重试');failSave=true;await click(selected());
  assert.equal(el('profileForm').dataset.open,'true');assert.equal(el('pfName').value,'标题失败后重试');
  assert.equal(notices.at(-1)[0],'无法保存同步配置');assert.equal(selected().disabled,false);
  const beforeHeaderPreview=bridge.api.previewConfigSync;let releaseHeaderPreview;
  bridge.api.previewConfigSync=async()=>new Promise(resolve=>{releaseHeaderPreview=resolve;});
  await click(selected());
  assert.equal(el('profileForm').dataset.open,'false');assert.equal(selected().disabled,false);
  assert.equal(saved.profiles.find(profile=>profile.id===saved.activeProfileId).name,'标题失败后重试');
  await click(selected());assert.equal(el('profileForm').dataset.open,'true');
  await act(async()=>releaseHeaderPreview(preview(saved.activeProfileId)));
  bridge.api.previewConfigSync=beforeHeaderPreview;
  pass('selected profile header saves and collapses, reopens on the next click, retains failed drafts for retry and releases its lock before preview refresh');
  bridge.api.previewConfigSync=async input=>({
    ...preview(input.activeProfileId ?? input.profileId),
    skipped: 3,
    warnings: 2,
    warningDetails: [{ relativePath: '.agents/agents/custom-research.md', messages: ['MCP 服务名已作为依赖说明保留，没有自动修改配置。'] }],
  });
  await click(el('refreshSyncBtn'));
  const notesTrigger = document.querySelector('.sync-notes-trigger[aria-label="同步说明"]');
  assert.ok(notesTrigger, 'sync explanation renders as a help icon trigger');
  assert.equal(document.querySelector('.sync-notes-popover'), null);
  await click(notesTrigger);
  const notesCard = document.querySelector('.sync-notes-popover');
  assert.ok(notesCard && notesCard.textContent.includes('同步说明') && notesCard.textContent.includes('MCP 连接'));
  await click(notesTrigger);
  assert.equal(document.querySelector('.sync-notes-popover'), null);
  pass('sync explanation opens in a popover card from the question-mark trigger and closes cleanly');
  console.log(JSON.stringify({passed:true,checks,scope:'actual React SyncPage and Base UI tabs with asynchronous bridge fixture; native WebView and filesystem verified separately'}));
}finally{await act(async()=>root.unmount());dom.window.close();delete globalThis.__syncDraftFixture;}
