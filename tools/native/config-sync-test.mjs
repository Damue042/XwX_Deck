import assert from 'node:assert/strict';
import {mkdtemp,realpath,writeFile,readFile,mkdir,rm,symlink,readdir,lstat,chmod} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {createHash} from 'node:crypto';
import {spawn} from 'node:child_process';
import {createInterface} from 'node:readline';
import {once} from 'node:events';
import {nativeTestBinary} from './test-support.mjs';
import {parse as parseToml} from 'smol-toml';
import {parse as parseYaml} from 'yaml';
const root=await mkdtemp(join(await realpath(tmpdir()),'xwxdeck-sync-'));
const source=join(root,'source'),target=join(root,'target');
const hash=b=>createHash('sha256').update(b).digest('hex');
let child,sequence=0;const queue=new Map();
function start(){child=spawn(nativeTestBinary,['--rpc','--pilot-root',root]);createInterface({input:child.stdout}).on('line',s=>{const response=JSON.parse(s);const callback=queue.get(response.requestId);queue.delete(response.requestId);callback?.(response);});child.stderr.on('data',s=>process.stderr.write(s));}
function rpcWithTimeout(timeoutMs,method,...args){return new Promise((resolve,reject)=>{const requestId=++sequence;const timeout=setTimeout(()=>{queue.delete(requestId);reject(Error(method+' timeout'));},timeoutMs);queue.set(requestId,v=>{clearTimeout(timeout);v.ok?resolve(v.result):reject(Error(v.error));});child.stdin.write(JSON.stringify({requestId,method,args})+'\n');});}
const rpc=(method,...args)=>rpcWithTimeout(15000,method,...args);
async function stop(){const done=once(child,'exit');child.stdin.end();assert.equal((await done)[0],0);}
const checks=[];function pass(s){checks.push(s);console.log('PASS '+s);}
const config={version:5,activeProfileId:'same-name-1',profiles:[{id:'same-name-1',name:'同步我的资料',sources:[source],target,targets:{claude:true,codex:true}}]};
async function fixture(relative,body){const path=join(source,relative);await mkdir(join(path,'..'),{recursive:true});await writeFile(path,body);return path;}
async function snapshot(path){const out=[];async function walk(dir){for(const name of(await readdir(dir)).sort()){const p=join(dir,name),meta=await lstat(p);if(meta.isDirectory())await walk(p);else if(name==='pilot.lock')out.push([p,meta.ino,meta.size,meta.mtimeMs]);else out.push([p,hash(await readFile(p))]);}}await walk(path);return out;}
try{
 start();await rpc('getState');await mkdir(source,{recursive:true});await mkdir(target,{recursive:true});
 const instruction=await fixture('X3CLAUDE.md','# Claude retained\n');await fixture('X3AGENTS.md','# Codex retained\n');
 const skill=await fixture('skills/Review/SKILL.md','---\nname: Review\ndescription: Review carefully\ndisable-model-invocation: true\n---\nUse /Review with $ARGUMENTS[0].\n');await fixture('skills/Review/data.bin',Buffer.from([0,255,13,10]));
 await fixture('.claude/agents/reviewer.md','---\nname: reviewer\ndescription: Review code\ntools: Read\n---\nReview ${CLAUDE_PROJECT_DIR}.\n');
 const original=await snapshot(source);await rpc('saveSyncConfig',config);const beforePreview=await snapshot(root);const preview=await rpc('previewConfigSync',{profileId:'same-name-1'});assert.equal(preview.ready,true);assert.ok(preview.add>=8);assert.deepEqual(await snapshot(root),beforePreview);assert.equal(preview.sourceSummaries[0].kind,'mixed');pass('preview is read-only and discovers internal instructions, skills, binary assets and native agent flavors');
 const missingSource=join(root,'missing-source');
 await assert.rejects(rpc('previewConfigSync',{...config,profiles:[{...config.profiles[0],sources:[source,missingSource]}]}),error=>error.message===`来源目录不存在：${missingSource}`);
 assert.deepEqual(await snapshot(root),beforePreview);
 assert.equal((await rpc('previewConfigSync',{profileId:config.activeProfileId})).ready,true);
 pass('one missing source reports its exact directory without changing files or the saved configuration; the valid configuration remains comparable');
 const run=await rpc('runConfigSync',{profileId:'same-name-1'});assert.equal(run.status,'completed');assert.equal(run.failed,0);assert.deepEqual(await snapshot(source),original);assert.equal(await readFile(join(target,'CLAUDE.md'),'utf8'),'# Claude retained\n');assert.equal(await readFile(join(target,'AGENTS.md'),'utf8'),'# Codex retained\n');assert.match(await readFile(join(target,'.agents/skills/review/SKILL.md'),'utf8'),/\$review.*__CODEX_SKILL_ARGUMENT_0__/);assert.match(await readFile(join(target,'.agents/skills/review/agents/openai.yaml'),'utf8'),/allow_implicit_invocation: false/);assert.deepEqual(await readFile(join(target,'.agents/skills/review/data.bin')),Buffer.from([0,255,13,10]));assert.match(await readFile(join(target,'.codex/agents/reviewer.toml'),'utf8'),/__CODEX_PROJECT_ROOT__/);const configBeforeRepeat=await lstat(join(root,'config-sync.json'));const repeat=await rpc('runConfigSync',{});assert.equal(repeat.completed,0);const configAfterRepeat=await lstat(join(root,'config-sync.json'));assert.equal(configAfterRepeat.ino,configBeforeRepeat.ino,'unchanged configuration must retain its file identity');assert.equal(configAfterRepeat.mtimeMs,configBeforeRepeat.mtimeMs,'unchanged configuration must not be rewritten');pass('actual file writes, Claude/Codex conversion, implicit invocation policy and repeatable ownership bookkeeping');
 const managed=join(target,'CLAUDE.md');await writeFile(managed,'# User local change\n');let p=await rpc('previewConfigSync',{});assert.equal(p.conflicts,0);assert.ok(p.update>0);await rpc('runConfigSync',{});assert.equal(await readFile(managed,'utf8'),'# Claude retained\n');await writeFile(instruction,'# New source\r\n');await rpc('runConfigSync',{});assert.equal(await readFile(managed,'utf8'),'# New source\r\n');const compact=JSON.parse(await readFile(join(root,'config-sync-manifest.json'),'utf8'));for(const entry of Object.values(compact.entries)){assert.deepEqual(Object.keys(entry).sort(),entry.mergedPolicyOriginal?['mergedPolicyOriginal','profileId','resource','targetPath']:['profileId','resource','targetPath']);}pass('ordinary sync copies exact current source bytes and records paths without historical hashes, versions or local exceptions');
 const unmanaged=join(target,'.claude/skills/review/data.bin');await writeFile(unmanaged,'later local bytes');await writeFile(join(target,'unrelated.txt'),'leave unrelated');await rm(join(source,'skills/Review'),{recursive:true});const removal=await rpc('runConfigSync',{});assert.equal(removal.status,'completed');await assert.rejects(readFile(unmanaged),{code:'ENOENT'});assert.equal(await readFile(join(target,'unrelated.txt'),'utf8'),'leave unrelated');assert.ok(removal.removed>=4);assert.ok((await readdir(join(root,'config-sync-backups'))).length);pass('source deletion cleans previously synchronized targets with backups and leaves unrelated target files untouched');
 // Legacy interrupted journal projection must not modify disk during preview.
 const legacy=join(target,'AGENTS.md'),bytes=Buffer.from('# Interrupted operation reached disk\n');await writeFile(legacy,bytes);const manifest=JSON.parse(await readFile(join(root,'config-sync-manifest.json'),'utf8'));const entry={...manifest.entries[legacy],targetHash:hash(bytes),targetNormalizedHash:hash(bytes)};const operation='1700000000000-a1b2c3d4',dir=join(root,'config-sync-journal/operations',operation);await mkdir(join(dir,'items'),{recursive:true});await writeFile(join(dir,'operation.json'),JSON.stringify({version:1,id:operation,profileId:'same-name-1',createdAt:1700000000000}));await writeFile(join(dir,'items/000000.json'),JSON.stringify({index:0,action:'write',resource:'instructions',relativePath:'AGENTS.md',targetPath:legacy,afterHash:hash(bytes),manifestAfter:entry}));// More than the former cap, plus a seven-digit sequence. Only the last
 // matching write should supply ownership; preview remains read-only.
 for (let index=1;index<=5001;index++) await writeFile(join(dir,'items',String(index).padStart(6,'0')+'.json'),JSON.stringify({index,action:'remove',resource:'instructions',relativePath:'CLAUDE.md',targetPath:managed}));
 await writeFile(join(dir,'items/999999.json'),JSON.stringify({index:999999,action:'write',resource:'instructions',relativePath:'AGENTS.md',targetPath:legacy,afterHash:hash(bytes),manifestAfter:{...entry,sourceHash:'stale'}}));
 await writeFile(join(dir,'items/1000000.json'),JSON.stringify({index:1000000,action:'write',resource:'instructions',relativePath:'AGENTS.md',targetPath:legacy,afterHash:hash(bytes),manifestAfter:entry}));
 await writeFile(join(root,'config-sync-journal/running.json'),JSON.stringify({id:operation}));const recoveryBefore=await snapshot(root);const previewStarted=Date.now();const projected=await rpcWithTimeout(90_000,'previewConfigSync',{});const previewMs=Date.now()-previewStarted;assert.equal(projected.conflicts,0);assert.deepEqual(await snapshot(root),recoveryBefore);const runStarted=Date.now();await rpcWithTimeout(90_000,'runConfigSync',{});console.log(JSON.stringify({journalRecovery:{items:5004,previewMs,runMs:Date.now()-runStarted}}));assert.equal(await readFile(legacy,'utf8'),'# Codex retained\n');await assert.rejects(readFile(join(root,'config-sync-journal/running.json')),/ENOENT/);pass('5004-item journal recovery preserves numeric sequence, accepts seven-digit items, previews read-only and adopts only bytes already present');
 await stop();start();assert.equal((await rpc('getSyncConfig')).profiles[0].name,'同步我的资料');assert.equal((await rpc('previewConfigSync',{})).conflicts,0);const sharedProfiles=await rpc('saveSyncConfig',{...config,profiles:[...config.profiles,{...config.profiles[0],id:'same-name-2'}]});assert.equal(sharedProfiles.profiles.length,2);await rpc('saveSyncConfig',config);await assert.rejects(rpc('saveSyncConfig',{...config,profiles:[{...config.profiles[0],sources:[target]}]}),/重叠/);const targetLink=join(root,'target-link');await symlink(target,targetLink,process.platform==='win32'?'junction':'dir');const sourceClaudeLink=join(root,'source-claude-link');await mkdir(join(target,'.claude'),{recursive:true});await symlink(join(target,'.claude'),sourceClaudeLink,process.platform==='win32'?'junction':'dir');await assert.rejects(rpc('saveSyncConfig',{...config,profiles:[{...config.profiles[0],sources:[sourceClaudeLink],target:targetLink}]}),/重叠/);const brokenLink=join(root,'broken-source-link');await symlink(join(root,'missing-link-target'),brokenLink,process.platform==='win32'?'junction':'dir');await assert.rejects(rpc('saveSyncConfig',{...config,profiles:[{...config.profiles[0],sources:[brokenLink]}]}),/符号链接目标不存在/);const linkedSaved=await rpc('saveSyncConfig',{...config,profiles:[{...config.profiles[0],target:targetLink}]});assert.equal(linkedSaved.profiles[0].target,targetLink);assert.equal((await rpc('previewConfigSync',{})).ready,true);await rpc('saveSyncConfig',config);const linkedSkillsExternal=join(root,'external-linked-skills');await mkdir(linkedSkillsExternal,{recursive:true});await writeFile(join(linkedSkillsExternal,'keep.txt'),'external-intact');const linkedSkillsSource=join(root,'linked-skills-source');await mkdir(join(linkedSkillsSource,'skills/demo'),{recursive:true});await writeFile(join(linkedSkillsSource,'skills/demo/SKILL.md'),'---\nname: demo\ndescription: Demo\n---\nDemo\n');const linkedSkillsTarget=join(root,'linked-skills-target');await mkdir(join(linkedSkillsTarget,'.claude'),{recursive:true});await symlink(linkedSkillsExternal,join(linkedSkillsTarget,'.claude/skills'),process.platform==='win32'?'junction':'dir');await rpc('saveSyncConfig',{version:5,activeProfileId:'parent-link-case',profiles:[...config.profiles,{id:'parent-link-case',name:'Parent link',sources:[linkedSkillsSource],target:linkedSkillsTarget,targets:{claude:true,codex:false}}]});const parentPreview=await rpc('previewConfigSync',{profileId:'parent-link-case'});assert.equal(parentPreview.ready,true);assert.ok(parentPreview.resolvable>=1);assert.equal(parentPreview.parentObstacles.length,1);assert.equal(parentPreview.parentObstacles[0].relativePath,'.claude/skills');const parentRun=await rpc('runConfigSync',{profileId:'parent-link-case'});assert.equal(parentRun.status,'completed');assert.equal(await readFile(join(linkedSkillsExternal,'keep.txt'),'utf8'),'external-intact');assert.equal((await readdir(linkedSkillsExternal)).length,1);assert.match(await readFile(join(linkedSkillsTarget,'.claude/skills/demo/SKILL.md'),'utf8'),/Demo/);await rpc('saveSyncConfig',config);pass('restart and stable IDs support shared target profiles, symlinked workspace roots, canonical overlap detection and parent link archiving without traversing external directories');
 const workspace=join(root,'workspace'), primary=join(workspace,'AICodingConfig');
 await mkdir(primary,{recursive:true});
 for(const selectedPath of [workspace, primary]){
  const discovery=await rpc('discoverConfigSyncWorkspace',{selectedPath});assert.equal(discovery.clientRoot,workspace);assert.equal(discovery.primarySource,primary);
 }
 pass('workspace discovery uses the chosen source directory');
 const policySource=join(root,'policy-source'),policyTarget=join(root,'policy-target');const skillDirectory=join(policySource,'skills','policy-safety');await mkdir(skillDirectory,{recursive:true});
 const policySkill=join(skillDirectory,'SKILL.md'),sourcePolicy=join(skillDirectory,'agents','openai.yaml'),asset=join(skillDirectory,'asset.bin');
 const skillContent='---\nname: policy-safety\ndescription: Preserve explicit user policy\ndisable-model-invocation: true\n---\nReview safely.\n';await writeFile(policySkill,skillContent);await writeFile(asset,Buffer.from([1,2,3]));
 await rpc('saveSyncConfig',{version:5,activeProfileId:'policy-safety',profiles:[{id:'policy-safety',name:'Policy safety',sources:[policySource],target:policyTarget,targets:{claude:false,codex:true}}]});await rpc('runConfigSync',{});
 const beforeInvalid=await snapshot(policyTarget);await mkdir(join(sourcePolicy,'..'),{recursive:true});await writeFile(sourcePolicy,'policy:\n  allow_implicit_invocation: true\n');await writeFile(policySkill,skillContent+'Changed source should not partly publish.\n');let invalid=await rpc('previewConfigSync',{});assert.ok(invalid.blocked>0);await rpc('runConfigSync',{});assert.deepEqual(await snapshot(policyTarget),beforeInvalid);await rm(sourcePolicy);await rpc('runConfigSync',{});pass('contradictory source policy protects the entire previously published Skill package instead of deleting or partly updating it');
 const targetPolicy=join(policyTarget,'.agents/skills/policy-safety/agents/openai.yaml');const explicit='# user comment\ninterface:\n  display_name: User choice\npolicy:\n  allow_implicit_invocation: true # explicit\n';await writeFile(targetPolicy,explicit);const changed=await rpc('previewConfigSync',{});assert.equal(changed.conflicts,0);assert.ok(changed.update>0);await rpc('runConfigSync',{});assert.match(await readFile(targetPolicy,'utf8'),/allow_implicit_invocation: false # explicit/);assert.match(await readFile(targetPolicy,'utf8'),/display_name: User choice/);pass('source policy updates directly while retaining unrelated target configuration fields and backups');
 const foreign=(await readFile(targetPolicy,'utf8')).replace('display_name: User choice','display_name: Later user choice');await writeFile(targetPolicy,foreign);await rpc('runConfigSync',{});await rm(skillDirectory,{recursive:true});await rpc('runConfigSync',{});const restoredPolicy=await readFile(targetPolicy,'utf8');assert.match(restoredPolicy,/display_name: Later user choice/);assert.match(restoredPolicy,/allow_implicit_invocation: true # explicit/);assert.ok(restoredPolicy.startsWith('# user comment'));pass('later edits to unrelated policy fields survive adoption and source removal while the original explicit invocation choice is restored');
 const largeSource=join(root,'large-source'),largeTarget=join(root,'large-target');
 for(let index=0;index<240;index++){const name=`bulk-${String(index).padStart(3,'0')}`,dir=join(largeSource,'skills',name);await mkdir(dir,{recursive:true});await writeFile(join(dir,'SKILL.md'),`---\nname: ${name}\ndescription: Large preview regression\n---\nPreview ${index}\n`);}
 await rpc('saveSyncConfig',{version:5,activeProfileId:'large',profiles:[{id:'large',name:'Large preview',sources:[largeSource],target:largeTarget,targets:{claude:false,codex:true}}]});
 const largePreview=await rpcWithTimeout(60000,'previewConfigSync',{});assert.equal(largePreview.truncated,false);assert.equal(largePreview.entries.length,240);assert.ok(largePreview.entries.some(entry=>entry.relativePath.includes('bulk-239')));
 const samples=[];let processing=true;const largeOperation=rpcWithTimeout(60000,'runConfigSync',{profileId:'large',progressId:'large-regression'}).finally(()=>{processing=false;});
 while(processing){const progress=await rpc('getConfigSyncProgress');if(progress?.progressId==='large-regression')samples.push(progress);await new Promise(resolve=>setTimeout(resolve,10));}
 const largeRun=await largeOperation;const finished=await rpc('getConfigSyncProgress');assert.equal(finished.phase,'done');assert.equal(finished.total,240);assert.ok(samples.some(item=>item.phase==='writing'&&item.completed>0&&item.completed<240));
 const counts=samples.filter(item=>item.phase==='writing').map(item=>item.completed);assert.deepEqual(counts,[...counts].sort((a,b)=>a-b));
 assert.equal(largeRun.written,240);assert.match(await readFile(join(largeTarget,'.agents/skills/bulk-239/SKILL.md'),'utf8'),/Preview 239/);
 pass('all 240 preview entries are returned without the old 120-item cutoff and the full plan writes the last item');
 pass('progress remains readable during a real run and reports monotonic completed file counts before final verification');
 const manifestFile=join(root,'config-sync-manifest.json'),beforeRepeat=JSON.parse(await readFile(manifestFile,'utf8'));
 await rpcWithTimeout(60000,'runConfigSync',{profileId:'large'});
 assert.deepEqual(JSON.parse(await readFile(manifestFile,'utf8')),beforeRepeat);
 pass('an unchanged repeat retains exact ownership metadata instead of regenerating timestamps and journals for each file');
 await writeFile(join(largeSource,'skills/bulk-000/SKILL.md'),'---\nname: bulk-000\ndescription: Changed file\n---\nChanged source\n');
 const incremental=await rpcWithTimeout(60000,'runConfigSync',{profileId:'large'});assert.equal(incremental.written,1);assert.equal((await rpc('getConfigSyncProgress')).total,1);
 const afterIncremental=JSON.parse(await readFile(manifestFile,'utf8')),untouched=Object.keys(beforeRepeat.entries).find(key=>key.replaceAll('\\','/').endsWith('/.agents/skills/bulk-239/SKILL.md'));assert.ok(untouched);assert.deepEqual(afterIncremental.entries[untouched],beforeRepeat.entries[untouched]);
 pass('incremental progress counts only the changed file and retains untouched ownership records exactly');
 const modelsSource=join(root,'model-source'),modelsTarget=join(root,'model-target');
 const roleModels={opus:'gpt-6.1-sol',sonnet:'gpt-6.1-terra',haiku:'gpt-6-luna'};
 for(const role of Object.keys(roleModels)){
  const path=join(modelsSource,'agents',role+'.md');await mkdir(join(path,'..'),{recursive:true});
  await writeFile(path,`---\nname: ${role}\ndescription: Model mapping fixture\nmodel: ${role}\n---\nReview with ${role}.\n`);
 }
 const explicitAgentPath=join(modelsSource,'agents','explicit.md');await writeFile(explicitAgentPath,'---\nname: explicit\ndescription: Explicit effort\nmodel: sonnet\neffort: low\n---\nExplicit choice.\n');
 const nativeAgent=join(modelsSource,'.codex/agents/native.toml');await mkdir(join(nativeAgent,'..'),{recursive:true});
 const nativeBytes='name = "native"\ndescription = "Native model choice"\nmodel = "chosen-native-model"\nmodel_reasoning_effort = "medium"\ndeveloper_instructions = "Keep native settings"\n';await writeFile(nativeAgent,nativeBytes);
 const modelFixtures = [
  ['exact', 'gpt-6.1-sol', 'gpt-6.1-sol'],
  ['cached', 'fixture-native', 'fixture-native'],
  ['published', 'relay/Model-ID', 'relay/Model-ID'],
  ['unmapped', 'fable', undefined],
  ['unknown', 'gpt-unknown-fixture', undefined],
  ['hidden', 'fixture-hidden', undefined],
  ['imageonly', 'gpt-image-2', undefined],
 ];
 for (const [name, model] of modelFixtures) {
  await writeFile(join(modelsSource, 'agents', name + '.md'),
   `---\nname: ${name}\ndescription: Model ID fixture\nmodel: ${model}\n---\nFixture.\n`);
 }
 const codexHome = join(root, 'codex');
 await mkdir(codexHome, { recursive: true });
 await writeFile(join(codexHome, 'models_cache.json'), JSON.stringify({ models: [
  { slug: 'fixture-native', visibility: 'list' },
  { slug: 'fixture-hidden', visibility: 'hide' },
  { slug: 'gpt-image-2', visibility: 'list' },
 ] }));
 await writeFile(join(codexHome, 'xwx-deck-model-catalog.json'), JSON.stringify({ models: [
  { slug: 'relay/Model-ID', visibility: 'list' },
 ] }));
 const modelsBefore=await snapshot(modelsSource);
 const modelsConfig = {version:5,activeProfileId:'model-mapping',profiles:[{id:'model-mapping',name:'Model mapping',sources:[modelsSource],target:modelsTarget,targets:{claude:true,codex:true}}]};
 const savedModelsConfig = await rpc('saveSyncConfig', modelsConfig);
 const modelPreview = await rpc('previewConfigSync', {});
 const mapped=await rpc('runConfigSync',{});assert.equal(mapped.failed,0);
 for(const [role,model]of Object.entries(roleModels)){
  const output=parseToml(await readFile(join(modelsTarget,'.codex/agents',role+'.toml'),'utf8'));
  assert.equal(output.model,model);assert.equal(output.model_reasoning_effort,'high');
  assert.deepEqual(await readFile(join(modelsTarget,'.claude/agents',role+'.md')),await readFile(join(modelsSource,'agents',role+'.md')));
 }
 assert.equal(parseToml(await readFile(join(modelsTarget,'.codex/agents/explicit.toml'),'utf8')).model_reasoning_effort,'low');
 assert.equal(await readFile(join(modelsTarget,'.codex/agents/native.toml'),'utf8'),nativeBytes);
 const agentPath = name => join(modelsTarget, '.codex/agents', name + '.toml');
 const writtenModel = async name => parseToml(await readFile(agentPath(name), 'utf8')).model;
 for (const [name, model, expected] of modelFixtures) {
  assert.equal(await writtenModel(name), expected, model);
  assert.equal(modelPreview.warningDetails.some(entry => entry.relativePath === `.codex/agents/${name}.toml` &&
   entry.messages.some(message => message.includes('没有配置对应的 Codex 模型映射'))), expected === undefined, model);
 }
 const correct = await readFile(agentPath('exact'), 'utf8');
 await writeFile(agentPath('exact'), correct.replace(/^model = .*\n/m, ''));
 const repairPreview = await rpc('previewConfigSync', {});
 assert.ok(repairPreview.entries.some(entry => entry.kind === 'update' && entry.relativePath === '.codex/agents/exact.toml'));
 assert.equal((await rpc('runConfigSync', {})).failed, 0);
 assert.equal(await readFile(agentPath('exact'), 'utf8'), correct);
 assert.deepEqual(await snapshot(modelsSource),modelsBefore);assert.equal((await rpc('runConfigSync',{})).completed,0);
 const changedRole=join(modelsSource,'agents','opus.md');await writeFile(changedRole,(await readFile(changedRole,'utf8')).replace('model: opus','model: haiku'));
 assert.equal((await rpc('runConfigSync',{})).failed,0);
 const changedAgent=parseToml(await readFile(join(modelsTarget,'.codex/agents/opus.toml'),'utf8'));assert.equal(changedAgent.model,'gpt-6-luna');assert.equal(changedAgent.model_reasoning_effort,'high');
 pass('selected source agent roles map opus/sonnet/haiku to Sol/Terra/Luna, default to high, preserve explicit effort and native choices, and update repeatably without changing source files');
 await rpc('saveSyncConfig', { ...modelsConfig, modelMapping: {
  ...savedModelsConfig.defaultModelMapping,
  rules: [
   { source: 'gpt-6.1-sol', target: 'inherit' },
   { source: 'relay/model-id', target: 'fixture-explicit-target' },
   ...savedModelsConfig.defaultModelMapping.rules,
  ],
 } });
 assert.equal((await rpc('runConfigSync', {})).failed, 0);
 assert.equal(await writtenModel('exact'), undefined);
 assert.equal(await writtenModel('published'), 'fixture-explicit-target');
 pass('existing exact Codex IDs are repaired on disk, while explicit mappings and inherit continue to win');
 const agSource=join(root,'ag-source'),agTarget=join(root,'ag-target');
 await mkdir(join(agSource,'skills/Review'),{recursive:true});await mkdir(join(agSource,'.claude/agents'),{recursive:true});await mkdir(join(agSource,'.agents/agents'),{recursive:true});
 await writeFile(join(agSource,'X3AGENTS.md'),'# Shared Antigravity rules\n');
 await writeFile(join(agSource,'skills/Review/SKILL.md'),'---\nname: Review\ndescription: Shared skill\ndisable-model-invocation: true\nallowed-tools: Read Edit\n---\nUse /Review with $ARGUMENTS[0]. Use Read and Edit.\n');
 await writeFile(join(agSource,'.claude/agents/research.md'),'---\nname: research\ndescription: Builtin clash fixture\ntools: Read, Bash\n---\nInspect ${CLAUDE_PROJECT_DIR}.\n');
 await writeFile(join(agSource,'.agents/agents/browser.md'),'---\nname: browser\ndescription: Native Antigravity fixture\nsubagent: true\nmainAgent: false\ntools:\n  - read_file\n---\nNative body.\n');
 await rpc('saveSyncConfig',{version:5,activeProfileId:'ag',profiles:[{id:'ag',name:'Antigravity',sources:[agSource],target:agTarget,targets:{claude:false,codex:true,antigravity:true}}]});
 const agRun=await rpc('runConfigSync',{});assert.equal(agRun.failed,0);
 assert.equal(await readFile(join(agTarget,'AGENTS.md'),'utf8'),'# Shared Antigravity rules\n');
 const agSkill=await readFile(join(agTarget,'.agents/skills/review/SKILL.md'),'utf8');assert.match(agSkill,/<skill-argument-0>/);assert.ok(!agSkill.includes('exec_command'));assert.match(await readFile(join(agTarget,'.agents/skills/review/agents/openai.yaml'),'utf8'),/allow_implicit_invocation: false/);
 const agConverted=await readFile(join(agTarget,'.agents/agents/custom-research.md'),'utf8');assert.match(agConverted,/name: custom-research/);assert.match(agConverted,/subagent: true/);assert.match(agConverted,/- run_command/);
 assert.match(await readFile(join(agTarget,'.agents/agents/browser.md'),'utf8'),/Native body\./);
 await rpc('saveSyncConfig',{version:5,activeProfileId:'ag',profiles:[{id:'ag',name:'Antigravity',sources:[agSource],target:agTarget,targets:{claude:false,codex:false,antigravity:true}}]});
 assert.equal((await rpc('runConfigSync',{})).failed,0);
 await assert.rejects(readFile(join(agTarget,'.codex/agents/research.toml')),{code:'ENOENT'});
 await assert.rejects(readFile(join(agTarget,'.agents/skills/review/agents/openai.yaml')),{code:'ENOENT'});
 assert.equal(await readFile(join(agTarget,'AGENTS.md'),'utf8'),'# Shared Antigravity rules\n');
 assert.ok((await readFile(join(agTarget,'.agents/agents/custom-research.md'),'utf8')).includes('custom-research'));
 pass('Antigravity sync shares AGENTS.md and portable skills safely with Codex, converts agents with builtin collision prefixing, and preserves shared outputs when Codex is disabled');

 const kiroSource = join(root, 'kiro-source');
 const kiroTarget = join(root, 'kiro-target');
 const secondSource = join(root, 'kiro-second-source');
 const writeKiroSource = async (relative, content, base = kiroSource) => {
   const path = join(base, relative);
   await mkdir(resolve(path, '..'), {recursive:true});
   await writeFile(path, content);
   return path;
 };
 const binary = Buffer.from([0, 255, 3]);
 await writeKiroSource('X3AGENTS.md', '# Kiro project rules\n');
 await writeKiroSource('.agents/skills/review/SKILL.md', '---\nname: review\ndescription: Review a change\nmodel: opus\n---\nUse this skill to inspect changes.\n');
 await writeKiroSource('.agents/skills/review/assets/data.bin', binary);
 await writeKiroSource('.agents/skills/review/agents/openai.yaml', 'interface:\n  display_name: Review\n');
 await writeKiroSource('.kiro/agents/native-only.json', '{"name":"native-only"}');
 const claudeAgent = '---\nname: planner\ndescription: Plan a change\nmodel: Opus\ntools: [Read, WebSearch, Bash(git status)]\ndisallowedTools: [WebSearch]\n---\nKiro plan prompt.\n';
 const claudePath = await writeKiroSource('.claude/agents/planner.md', claudeAgent);
 await writeKiroSource('.codex/agents/planner.toml', 'name = "planner"\ndescription = "Lower priority"\nmodel = "gpt-6-luna"\ndeveloper_instructions = "Lower priority prompt"\n');
 const codexPath = await writeKiroSource('.codex/agents/reviewer.toml', 'name = "reviewer"\ndescription = "Review a change"\nmodel = "gpt-6.1-terra"\ndeveloper_instructions = "Kiro review prompt."\n');
 await writeKiroSource('.claude/agents/reviewer.md', claudeAgent.replace('planner', 'reviewer'), secondSource);
 await writeKiroSource('.agents/agents/helper.md', '---\nname: helper\ndescription: Small tasks\nmodel: claude-haiku-4-5\nsubagent: true\n---\nKiro helper prompt.\n');
 await writeKiroSource('agents/inherit.agent.md', '---\nname: inherit\ndescription: Default model\nmodel: unknown-model\n---\nUse the session model.\n');
 await mkdir(join(kiroTarget, '.kiro/agents'), {recursive:true});
 const localAgent = join(kiroTarget, '.kiro/agents/local.json');
 await writeFile(localAgent, '{"name":"local"}');
 const kiroProfile = {id:'kiro', name:'Kiro', sources:[kiroSource,secondSource], target:kiroTarget, targets:{claude:false,codex:false,kiro:true}};
 const kiroConfig = {version:5, autoSync:false, activeProfileId:'kiro', profiles:[kiroProfile]};
 assert.equal((await rpc('saveSyncConfig',kiroConfig)).profiles[0].targets.kiro,true);
 const oldKiroPath = join(kiroTarget, '.kiro/agents/planner.json');
 const oldKiroJson = '{"name":"planner","model":"claude-opus-5.5","prompt":"Previous export"}';
 await writeFile(oldKiroPath, oldKiroJson);
 const kiroManifestPath = join(root, 'config-sync-manifest.json');
 const kiroManifest = JSON.parse(await readFile(kiroManifestPath, 'utf8'));
 kiroManifest.entries[oldKiroPath] = {profileId:'kiro', resource:'agents', targetPath:oldKiroPath};
 await writeFile(kiroManifestPath, JSON.stringify(kiroManifest));
 const readKiroAgent = async name => {
   const markdown = await readFile(join(kiroTarget, `.kiro/agents/${name}.md`), 'utf8');
   const match = /^---\n([\s\S]*?)\n---\n\n([\s\S]*)\n$/.exec(markdown);
   assert.ok(match, 'Kiro Agent has YAML frontmatter and a Markdown body');
   return {...parseYaml(match[1]), body:match[2]};
 };
 const kiroPreview = await rpc('previewConfigSync',{});
 assert.equal(kiroPreview.blocked,0);
 assert.deepEqual(kiroPreview.entries.filter(entry=>entry.kind==='add').map(entry=>entry.relativePath).sort(),[
   '.kiro/agents/helper.md', '.kiro/agents/inherit.md', '.kiro/agents/planner.md',
   '.kiro/agents/reviewer.md', '.kiro/skills/review/SKILL.md', '.kiro/skills/review/assets/data.bin', 'AGENTS.md'
 ]);
 assert.deepEqual(kiroPreview.entries.filter(entry=>entry.kind==='remove').map(entry=>entry.relativePath),['.kiro/agents/planner.json']);
 const plannerMarkdown = join(kiroTarget,'.kiro/agents/planner.md');
 await writeFile(plannerMarkdown,'Existing read-only file.\n');
 await chmod(plannerMarkdown,0o444);
 try {
   const interruptedKiro = await rpc('runConfigSync',{});
   assert.equal(interruptedKiro.status,'partial');
   assert.equal(interruptedKiro.removed,0);
   assert.equal(await readFile(oldKiroPath,'utf8'),oldKiroJson);
 } finally {
   await chmod(plannerMarkdown,0o666);
 }
 assert.equal((await rpc('runConfigSync',{})).status,'completed');
 await assert.rejects(readFile(oldKiroPath),{code:'ENOENT'});
 assert.equal(await readFile(localAgent,'utf8'),'{"name":"local"}');
 const planner = await readKiroAgent('planner');
 assert.equal(planner.model,'claude-opus-5.5');
 assert.equal(planner.prompt,undefined);
 assert.equal(planner.body,'Kiro plan prompt.');
 assert.deepEqual(planner.tools,['read_file']);
 assert.deepEqual(planner.excludedTools,['web_search']);
 assert.equal((await readKiroAgent('reviewer')).model,'claude-sonnet-5.5');
 assert.equal((await readKiroAgent('reviewer')).body,'Kiro review prompt.');
 assert.equal((await readKiroAgent('helper')).model,'claude-haiku-5.5');
 assert.equal((await readKiroAgent('inherit')).model,undefined);
 const kiroSkill = await readFile(join(kiroTarget,'.kiro/skills/review/SKILL.md'),'utf8');
 assert.doesNotMatch(kiroSkill,/^model:/m);
 assert.deepEqual(await readFile(join(kiroTarget,'.kiro/skills/review/assets/data.bin')),binary);
 assert.equal((await rpc('runConfigSync',{})).completed,0);
 pass('Kiro Markdown sync writes the three model IDs and retires owned JSON only after the Markdown replacement succeeds');

 await writeFile(claudePath,'---\nname: [invalid\n---\nInvalid Agent.\n');
 await writeFile(codexPath,'name = "reviewer"\ndescription = "Updated"\nmodel = "gpt-6.1-terra"\ndeveloper_instructions = "Updated prompt."\n');
 const partialKiro = await rpc('runConfigSync',{});
 assert.equal(partialKiro.status,'partial');
 assert.equal((await readKiroAgent('planner')).body,'Kiro plan prompt.');
 assert.equal((await readKiroAgent('reviewer')).body,'Updated prompt.');
 await writeFile(claudePath,claudeAgent.replace('Kiro plan prompt.','Fixed prompt.'));
 assert.equal((await rpc('runConfigSync',{})).status,'completed');
 assert.equal((await readKiroAgent('planner')).body,'Fixed prompt.');
 pass('Kiro conversion errors keep old output while independent writes complete, and a retry applies the repaired Agent');

 const otherKiroProfile = {...kiroProfile,id:'kiro-other'};
 await rpc('saveSyncConfig',{...kiroConfig,profiles:[kiroProfile,otherKiroProfile]});
 assert.equal((await rpc('runConfigSync',{profileId:'kiro-other'})).status,'completed');
 const codexProfile = {...kiroProfile,targets:{claude:false,codex:true}};
 const disabledKiro = await rpc('saveSyncConfig',{...kiroConfig,profiles:[codexProfile,otherKiroProfile]});
 assert.equal(disabledKiro.profiles[0].targets.kiro,undefined);
 assert.equal((await rpc('runConfigSync',{})).status,'completed');
 assert.equal((await readKiroAgent('planner')).body,'Fixed prompt.');
 const disabledOther = {...otherKiroProfile,targets:{claude:false,codex:false}};
 await rpc('saveSyncConfig',{...kiroConfig,profiles:[codexProfile,disabledOther]});
 assert.equal((await rpc('runConfigSync',{profileId:'kiro-other'})).status,'completed');
 await assert.rejects(readKiroAgent('planner'),{code:'ENOENT'});
 await assert.rejects(readFile(join(kiroTarget,'.kiro/skills/review/SKILL.md')),{code:'ENOENT'});
 assert.equal(await readFile(localAgent,'utf8'),'{"name":"local"}');
 assert.equal(await readFile(join(kiroTarget,'AGENTS.md'),'utf8'),'# Kiro project rules\n');
 assert.ok(await readFile(join(kiroTarget,'.codex/agents/reviewer.toml')));
 pass('disabling Kiro retires only its owned outputs and preserves shared paths, other profiles and local Kiro files');

 await stop();console.log(JSON.stringify({passed:true,checks,scope:'isolated actual filesystem only; no user client configuration accessed'}));
}finally{if(child?.exitCode===null)child.kill('SIGKILL');await rm(root,{recursive:true,force:true});}
