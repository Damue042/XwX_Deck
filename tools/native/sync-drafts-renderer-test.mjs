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
dom.window.Element.prototype.getAnimations ??= () => [];
globalThis.IS_REACT_ACT_ENVIRONMENT = true;
dom.window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
const { default: React, act } = await import('react'), { createRoot } = await import('react-dom/client');
const profile = id => ({ id, name: '同名配置', sources: ['/source-' + id], target: '/target-' + id, targets: { claude: true, codex: true } });
let saved = { version: 5, activeProfileId: 'a', profiles: [profile('a'),profile('b')] }, notify, choose = [], failSave = false, holdPreview = false, releasePreview;
saved.defaultModelMapping = { defaultReasoningEffort: 'high', rules: [{ source: 'opus', target: 'previous-model' }, { source: 'haiku', target: 'inherit' }] };
const saves = [], notices = [], previews = [], checks = [], confirmations = [], feedbacks = [];
const preview = id => ({ profileId: id, add: 1, update: 0, remove: 0, unchanged: 0, blocked: 0, skipped: 0, conflicts: 0, entries: [], ready: true });
const bridge = { syncConfig: structuredClone(saved), patch(patch) { Object.assign(bridge, patch); notify?.(); }, api: {
  async saveSyncConfig(config) { saves.push(structuredClone(config)); if (failSave) { failSave = false; throw Error('synthetic failure'); } saved = structuredClone(config); return structuredClone(saved); },
  async previewConfigSync(config) { previews.push(structuredClone(config)); if(holdPreview && config.profiles)return new Promise(resolve=>{releasePreview=resolve;});return preview(config.activeProfileId ?? config.profileId); },
  async chooseDirectory() { return choose.shift(); }, async discoverConfigSyncWorkspace() { return undefined; },
  async runConfigSync({profileId}) { return { status: 'completed', completed: 1, failed: 0, issues: [], preview: preview(profileId) }; },
} };
bridge.providers = { active: { codex: 'other', claude: 'secondary-team' }, connections: [
  { id: 'other', adapter: 'responses' }, { id: 'secondary-default', adapter: 'responses' }, { id: 'secondary-team', adapter: 'anthropic-messages' }
] };
const catalogReads = [];
const resolveFreshCatalogs = [];
bridge.api.fetchProviderModels = async ({ providerId, refresh }) => {
  catalogReads.push([providerId, refresh]);
  if (refresh) return new Promise(resolve => { resolveFreshCatalogs.push(resolve); });
  return providerId === 'other'
    ? [{ id: 'other-provider-model', vendor: 'OpenAI', clients: ['codex'] }]
    : [{ id: 'cached-model', vendor: 'OpenAI', clients: ['codex'] }];
};
globalThis.__syncDraftFixture = { bridge, toast: (...args) => notices.push(args), feedback: ctx => feedbacks.push(ctx), confirm:input=>{confirmations.push(input);return true;} };
const rootPath = resolve(import.meta.dirname,'../..'), entry = resolve(rootPath,'src/renderer/edition/tools/SyncPage.tsx');
const bundle = await esbuild.build({entryPoints:[entry],bundle:true,platform:'node',format:'cjs',write:false,alias:{'@':resolve(rootPath,'src/renderer')},external:['react','react/*','react-dom','react-dom/*'],plugins:[{name:'sync-bridge-fixture',setup(build){
  build.onResolve({filter:/^(?:@\/(bridge\/store|lib\/toast|components\/ui\/confirm-dialog)|\.\/confirm-dialog)$/}, args=>({path:args.path,namespace:'fixture'}));
  build.onLoad({filter:/.*/,namespace:'fixture'}, args=>({loader:'js',contents:args.path.endsWith('/store') ? 'export const useBridge=()=>globalThis.__syncDraftFixture.bridge;' : args.path.endsWith('/toast') ? 'export const showToast=(...args)=>globalThis.__syncDraftFixture.toast(...args);export const showErrorToast=showToast;export const openDiagnosticFeedback=ctx=>globalThis.__syncDraftFixture.feedback(ctx);' : 'export const useConfirm=()=>async input=>globalThis.__syncDraftFixture.confirm(input);'}));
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
  assert.equal(document.querySelector('.sync-settings-title h3').textContent, '模型映射');
  assert.ok(document.querySelector('[aria-label="模型映射说明"]'));
  // Browse mode is strictly read-only: single header Edit entry, plain source -> target text, no combobox/delete/add/reset controls.
  assert.ok(document.querySelector('.sync-settings-edit-toggle'));
  assert.equal(document.querySelector('.sync-settings-reset'), null);
  assert.equal(document.querySelector('.sync-model-remove'), null);
  assert.equal(document.querySelector('.sync-settings-actions'), null);
  assert.equal(document.querySelector('.sync-model-source-btn'), null);
  assert.equal(document.querySelector('.sync-model-combobox'), null);
  assert.equal(document.querySelector('.sync-model-source').textContent, 'opus');
  assert.equal(document.querySelector('.sync-model-target').textContent, 'previous-model');
  assert.equal(document.querySelectorAll('.sync-model-target')[1].textContent, '继承默认模型');
  assert.ok(document.querySelector('.sync-model-arrow'));
  // Only the top-right Edit toggle enters edit mode; blurring an untouched source input must NOT persist defaults.
  await click(document.querySelector('.sync-settings-edit-toggle'));
  assert.equal(document.querySelector('.sync-settings-reset'), null);
  assert.ok(document.querySelector('.sync-model-remove'));
  assert.ok(document.querySelector('.sync-model-arrow'));
  assert.ok(document.querySelector('.sync-model-combobox'));
  assert.ok(document.querySelector('.sync-settings-actions'));
  const sourceInput1 = document.querySelector('input[aria-label="源模型 1"]');
  const savesBeforeBlur = saves.length;
  await act(async () => {
    sourceInput1.focus();
    sourceInput1.dispatchEvent(new dom.window.FocusEvent('blur', { bubbles: true }));
  });
  assert.equal(saves.length, savesBeforeBlur);
  assert.equal(saved.modelMapping, undefined);
  await click(document.querySelector('.sync-settings-edit-toggle.is-done'));
  assert.equal(document.querySelector('.sync-model-remove'), null);
  assert.equal(document.querySelector('.sync-model-combobox'), null);
  pass('untouched source blur stays implicit without persisting local overrides');
  assert.ok(catalogReads.some(([id, refresh]) => id === 'secondary-team' && refresh === false));
  assert.ok(catalogReads.some(([id, refresh]) => id === 'other' && refresh === false));
  await click(document.querySelector('.sync-settings-edit-toggle'));
  const targetInput = () => document.querySelector('input[aria-label="目标模型 1"]');
  assert.equal(targetInput().value, 'previous-model');
  await click(targetInput().closest('[data-slot="combobox-input-group"]').querySelector('[data-slot="combobox-trigger"]'));
  const options = () => [...document.querySelectorAll('[role="option"]')];
  assert.ok(options().map(option => option.textContent).includes('cached-model'));
  assert.ok(options().map(option => option.textContent).includes('other-provider-model'));
  assert.ok(options().map(option => option.textContent).includes('gpt-6.1-sol'));
  const model = { id: 'Catalog/Chat-V2', vendor: 'OpenAI', clients: ['codex'] };
  await act(async () => {
    for (const resolve of resolveFreshCatalogs.splice(0)) {
      resolve([model, { ...model, id: 'retired', runtimeRetired: true },
        { ...model, id: 'text-embedding-v3' }, { ...model, id: 'excel-only', clients: ['excel'] }]);
    }
  });
  assert.ok(options().map(option => option.textContent).includes(model.id));
  assert.ok(!options().map(option => option.textContent).includes('retired'));
  const chooseModel = choice => act(async () => {
    const down = new MouseEvent('pointerdown', { bubbles: true, button: 0, buttons: 1 });
    Object.defineProperty(down, 'pointerType', { value: 'mouse' });
    choice.dispatchEvent(down);
    choice.click();
  });
  await chooseModel(options().find(option => option.textContent === model.id));
  assert.equal(saved.modelMapping.rules[0].target, model.id);
  await click(document.querySelector('[aria-label="关闭同步设置"]'));
  await click(document.querySelector('[aria-label="同步设置"]'));
  assert.equal(document.querySelector('.sync-model-target').textContent, model.id);
  await click(document.querySelector('.sync-settings-edit-toggle'));
  assert.equal(targetInput().value, model.id);
  const legacyInput = document.querySelector('input[aria-label="目标模型 2"]');
  assert.equal(legacyInput.value, '');
  assert.equal(saved.modelMapping.rules[1].target, 'inherit');
  const manualModel = 'Custom/Chat-V3';
  const beforeManual = saves.length;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(legacyInput, '  ' + manualModel + '  ');
    legacyInput.dispatchEvent(new Event('input', { bubbles: true }));
  });
  assert.equal(saves.length, beforeManual);
  await act(async () => legacyInput.dispatchEvent(new window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true })));
  assert.equal(saved.modelMapping.rules[1].target, manualModel);
  // Clicking the pinned footer action starts custom entry, filters to the empty notice, and clicking the create footer commits it.
  await click(targetInput().closest('[data-slot="combobox-input-group"]').querySelector('[data-slot="combobox-trigger"]'));
  const enterCustomBtn = document.querySelector('[data-sync-model-action="enter-custom"]');
  assert.ok(enterCustomBtn, 'pinned add-custom-model footer button is visible');
  await click(enterCustomBtn);
  assert.equal(targetInput().value, '');
  const footerModel = 'Custom/Footer-V4';
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(targetInput(), footerModel);
    targetInput().dispatchEvent(new Event('input', { bubbles: true }));
  });
  assert.ok(document.querySelector('.sync-model-popup .xwx-choice-empty')?.textContent.includes('列表中无此模型'));
  const createFooterBtn = document.querySelector('[data-sync-model-action="create-custom"]');
  assert.ok(createFooterBtn?.textContent.includes(footerModel));
  await click(createFooterBtn);
  assert.equal(saved.modelMapping.rules[0].target, footerModel);
  await click(document.querySelector('[aria-label="关闭同步设置"]'));
  await click(document.querySelector('[aria-label="同步设置"]'));
  assert.equal(document.querySelector('.sync-model-target').textContent, footerModel);
  assert.equal(document.querySelectorAll('.sync-model-target')[1].textContent, manualModel);
  pass('manual model commits via Enter or pinned custom footer action, replaces a legacy rule and persists when reopening');
  // Reset default is revealed only inside edit mode after a custom edit exists.
  assert.equal(document.querySelector('.sync-settings-reset'), null);
  await click(document.querySelector('.sync-settings-edit-toggle'));
  assert.ok(document.querySelector('.sync-settings-reset'));
  await click(document.querySelector('.sync-settings-reset'));
  assert.equal(document.querySelector('.sync-settings-reset'), null);
  await click(document.querySelector('[aria-label="关闭同步设置"]'));
  assert.equal(saved.modelMapping, undefined);
  pass('mapping loads all configured provider connections, refreshes selectable IDs, and preserves, saves and resets the chosen model');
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
    '来源目录不存在：E:\\workspace\\project\\missing-config',
    { message: '来源目录不存在：E:\\workspace\\project\\missing-config' },
    Error('来源目录不存在：E:\\workspace\\project\\missing-config\ntechnical stack'),
  ]) {
    bridge.api.previewConfigSync = async () => { throw error; };
    await click(el('refreshSyncBtn'));
    assert.equal(document.querySelector('.sum-main').textContent,'无法比较');
    assert.match(el('syncDetail').textContent,/来源目录不存在：E:\\workspace\\project\\missing-config/);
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
  const targetSwitch = key => document.querySelector(`[data-target="${key}"]`);
  const heldTargetPreviews = [];
  bridge.api.previewConfigSync = config => new Promise(resolve => {
    heldTargetPreviews.push({config, resolve});
  });
  assert.equal(targetSwitch('kiro').getAttribute('aria-checked'),'false');
  await click(targetSwitch('kiro'));
  assert.equal(saved.profiles.find(p=>p.id === saved.activeProfileId).targets.kiro,true);
  assert.equal(targetSwitch('kiro').disabled,false);
  await click(targetSwitch('claude'));
  await click(targetSwitch('codex'));
  assert.equal(heldTargetPreviews.length,3);
  assert.deepEqual(saved.profiles.find(p=>p.id === saved.activeProfileId).targets,{claude:false,codex:false,kiro:true});
  await act(async()=>heldTargetPreviews[2].resolve(preview(saved.activeProfileId)));
  await act(async()=>heldTargetPreviews.slice(0,2).forEach(({resolve})=>resolve({...preview(saved.activeProfileId),add:99})));
  assert.equal(targetSwitch('kiro').getAttribute('aria-checked'),'true');
  assert.equal(el('syncPending').textContent,'1');
  assert.equal(el('runSyncBtn').disabled,false);
  bridge.api.previewConfigSync = normalPreview;
  pass('the Kiro switch defaults off, persists independently, and permits the next operation before delayed previews return');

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
  assert.equal(document.querySelector('[role="progressbar"]'),null);
  assert.equal(primary.textContent,'同步中…');
  progressSnapshot={progressId:'previous-operation',profileId:saved.activeProfileId,phase:'writing',completed:3,total:3};
  const poll = async () => act(async()=>{await new Promise(resolve=>setTimeout(resolve,300));});
  await poll();
  assert.equal(document.querySelector('[role="progressbar"]'),null);
  assert.equal(document.querySelectorAll('[data-sync-state]').length,0);
  assert.equal(document.querySelectorAll('.sync-row-cleared').length,0);
  assert.ok(!document.querySelector('.sum-main').textContent.includes('3 / 3'));
  progressSnapshot={...progressSnapshot,progressId:runRequest.progressId,completed:2,total:3};
  await poll();
  assert.equal(document.querySelector('[role="progressbar"]'),null);
  assert.equal(document.querySelectorAll('[data-sync-state]').length,0);
  assert.equal(document.querySelectorAll('.sync-row-cleared').length,2);
  assert.equal(document.querySelector('.sum-main').textContent,'2 / 3 项已处理');
  assert.equal(primary.textContent,'同步中…');
  pass('sync progress drains the pending queue in real time with the matching top summary count without a progress bar or per-row state flipping');
  progressSnapshot={...progressSnapshot,phase:'checking',completed:3,total:3};
  await poll();
  assert.equal(document.querySelector('[role="progressbar"]'),null);
  assert.equal(primary.textContent,'同步中…');
  assert.equal(document.querySelector('.sum-main').textContent,'3 / 3 项已处理');
  assert.equal(document.querySelectorAll('.sync-row-cleared').length,3);
  const failedPreview={...conflictPreview,update:0,remove:0,conflicts:0,resolvable:0,blocked:1,entries:[{kind:'blocked',resource:'instructions',relativePath:'AGENTS.md',targetPath:'/target-b/AGENTS.md',detail:'permission denied',resolvable:false}]};
  await act(async()=>releaseRun({status:'partial',completed:2,failed:1,issues:[{targetPath:'/target-b/AGENTS.md',message:'permission denied'}],preview:failedPreview}));
  assert.equal(document.querySelector('[role="progressbar"]'),null);
  assert.equal(document.querySelectorAll('[data-sync-state]').length,0);
  assert.equal(document.querySelectorAll('.sync-row-cleared').length,0);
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
  assert.equal(document.querySelector('.sync-settled'),null);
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
    workspaceRoot:'/workspace',clientRoot:'/workspace/Project',
    primarySource:'/workspace/Project/AIConfig',
  });
  choose.push('/workspace/Project');
  await click(document.querySelector('[data-src-choose="0"]'));
  assert.deepEqual([...document.querySelectorAll('[data-src-choose]')].map(button=>button.title),[
    '/workspace/Project/AIConfig',
  ]);
  bridge.api.discoverConfigSyncWorkspace = async () => undefined;
  choose.push('/explicit-extra-source');
  await click(el('srcAdd'));
  assert.equal(document.querySelectorAll('[data-src-choose]').length,2);
  assert.equal(document.querySelector('[data-src-choose="1"]').title,'/explicit-extra-source');
  await click(el('pfCancel'));
  pass('workspace discovery populates primary source and keeps explicitly added sources');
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
  assert.equal(document.querySelector('.sync-notes-popover')?.className ?? null, null);
  await click(notesTrigger);
  const notesCard = document.querySelector('.sync-notes-popover');
  assert.ok(notesCard && notesCard.textContent.includes('同步说明') && notesCard.textContent.includes('MCP 连接'));
  await click(notesTrigger);
  await act(async () => new Promise(resolve => setTimeout(resolve, 25)));
  assert.equal(document.querySelector('.sync-notes-popover')?.className ?? null, null);
  pass('sync explanation opens in a popover card from the question-mark trigger and closes cleanly');
  // Parent directory symlink obstacles surface in the summary detail alongside the red automatic action.
  bridge.api.previewConfigSync = async input => ({
    ...preview(input.activeProfileId ?? input.profileId),
    add: 0,
    update: 2,
    resolvable: 2,
    parentObstacles: [{ relativePath: '.claude/skills', targetPath: '/target-a/.claude/skills', isLink: true, linkTarget: '/source-a/skills' }],
    entries: [{ kind: 'update', resource: 'skills', relativePath: '.claude/skills/demo/SKILL.md', targetPath: '/target-a/.claude/skills/demo/SKILL.md', resolvable: true }],
  });
  await click(el('refreshSyncBtn'));
  assert.match(el('syncDetail').textContent, /\.claude\/skills/);
  assert.equal(el('resolveSyncBtn').textContent, '自动处理');
  assert.ok(!document.querySelector('.sync-bar').textContent.includes('手动'));
  pass('parent symlink obstacles explain which directory will be backed up and enable one-click automatic handling');
  // Missing source on a multi-source profile exposes both one-click removal and diagnostic feedback.
  await click(selected());
  bridge.api.discoverConfigSyncWorkspace = async () => undefined;
  choose.push('/missing-extra-source');
  await click(el('srcAdd'));
  await click(el('pfSave'));
  const sourcesBeforeQuickFix = [...saved.profiles.find(p => p.id === saved.activeProfileId).sources];
  assert.ok(sourcesBeforeQuickFix.includes('/missing-extra-source'));
  let previewShouldFail = true;
  bridge.api.previewConfigSync = async input => {
    if (previewShouldFail) throw Error('来源目录不存在：/missing-extra-source');
    return preview(input.activeProfileId ?? input.profileId);
  };
  await click(el('refreshSyncBtn'));
  assert.equal(el('syncQuickFixBtn').textContent, '移除失效来源');
  assert.deepEqual(
    [...el('syncDetail').querySelectorAll('button')].map(button => button.textContent),
    ['移除失效来源', '反馈此问题']
  );
  const feedbackBtn = el('syncDetail').querySelector('.sync-report-action');
  assert.ok(feedbackBtn);
  const beforeFeedbacks = feedbacks.length;
  await click(feedbackBtn);
  assert.equal(feedbacks.length, beforeFeedbacks + 1);
  assert.equal(feedbacks.at(-1).source, 'config-sync');
  assert.match(feedbacks.at(-1).error, /来源目录不存在：\/missing-extra-source/);
  previewShouldFail = false;
  await click(el('syncQuickFixBtn'));
  assert.deepEqual(
    saved.profiles.find(p => p.id === saved.activeProfileId).sources,
    sourcesBeforeQuickFix.filter(source => source !== '/missing-extra-source')
  );
  assert.equal(el('syncPending').textContent, '1');
  assert.equal(el('syncDetail'), null);
  pass('preview failures expose diagnostic feedback and one-click removal for missing sources');
  console.log(JSON.stringify({passed:true,checks,scope:'actual React SyncPage and Base UI tabs with asynchronous bridge fixture; native WebView and filesystem verified separately'}));
}finally{await act(async()=>root.unmount());dom.window.close();delete globalThis.__syncDraftFixture;}
