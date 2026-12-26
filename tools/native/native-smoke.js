(async () => {
  const checks = [];
  const consoleErrors = [];
  window.addEventListener('error', event => {
    consoleErrors.push({
      message: event.message,
      page: document.querySelector('.page.current')?.id,
      panel: document.querySelector('.side-panel[data-open]')?.querySelector('.side-panel-title')?.textContent,
      after: checks.at(-1),
    });
  });
  const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
  const wait = async (test, label) => {
    void window.__TAURI__?.core.invoke('pilot_smoke_progress', { checks: [...checks], pending: label }).catch(() => {});
    for (let i = 0; i < 100; i++) { if (await test()) return; await delay(100); }
    throw new Error(`Timed out: ${label}; page=${document.querySelector('.page.current')?.id}; clients=${JSON.stringify([...document.querySelectorAll('[data-client-tab]')].map(tab=>({id:tab.dataset.clientTab,selected:tab.getAttribute('aria-selected')})))}; dialogs=${JSON.stringify([...document.querySelectorAll('[role=dialog]:not([data-position])')].map(dialog=>dialog.id))}; notifications=${JSON.stringify([...document.querySelectorAll('[data-slot="toast-title"]')].map(title=>({title:title.textContent,ending:title.closest('[aria-hidden="true"]')!==null})))}; visibility=${document.visibilityState}; focused=${document.hasFocus()}; syncTabs=${JSON.stringify([...document.querySelectorAll("#profileSeg [role=tab]")].map(tab=>({text:tab.textContent,selected:tab.getAttribute("aria-selected"),disabled:tab.disabled})))}`);
  };
  const check = (label, value) => { if (!value) throw new Error(label); checks.push(label); void window.__TAURI__.core.invoke('pilot_smoke_progress', {checks: [...checks]}).catch(() => {}); };
  const layerEvidence = [], hotSwitchNotices = [], environmentBlocks = [];
  let keyMetrics;
  let updateCueEvidence;
  const toastByTitle = text => [...document.querySelectorAll('[data-slot=toast-title]')].filter(title => !title.closest('[aria-hidden=true]')).find(title => title.textContent === text)?.closest('[data-position]');
  const dismissToasts = async () => { for(let i=0; i<30; i++) { const titles=[...document.querySelectorAll('[data-slot=toast-title]')].filter(title=>!title.closest('[aria-hidden=true]')); if(!titles.length) return; for(const title of titles) title.closest('[data-position]')?.querySelector('[data-slot=toast-close]')?.click(); await delay(300); } };
  const publishNotice = notice => window.__TAURI__.core.invoke('pilot_rpc', {method:'smokeNotice',args:[notice]});
  const modelMenuReady = () => { const menu=document.querySelector('.model-choice-positioner:not([hidden])'); const popup=menu?.querySelector('.xwx-choice-popup'); return popup && getComputedStyle(menu).opacity === '1' && !popup.hasAttribute('data-starting-style') && popup.querySelector('[role=option]')?.getBoundingClientRect().height>0; };
  async function checkEditorLayout(label) {
    for (const [width, height] of [[1040, 560], [780, 480]]) {
      await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeResizeWindow', args: [{ width, height }] });
      await delay(250);
      const dialog = document.querySelector('#add-configuration-dialog').getBoundingClientRect();
      const actions = [...document.querySelectorAll('#provider-editor .prov-save-bar button')];
      check(`${label} actions are fully visible and clickable at ${width}x${height}`, actions.length >= 2 && actions.every(button => {
        const r = button.getBoundingClientRect(); const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
        return r.height >= 28 && r.top >= dialog.top && r.bottom <= dialog.bottom - 8 && r.bottom <= innerHeight && (hit === button || button.contains(hit));
      }));
      const fields = document.querySelector('.provider-editor-fields');
      if(width===1040) {
        fields.scrollTop=0;await delay(100);
        check(`${label} all three basic fields fit the default window without a clipped Key`,document.querySelector('#provider-key').getBoundingClientRect().bottom<=fields.getBoundingClientRect().bottom);
      }
      fields.scrollTop = fields.scrollHeight; await delay(100);
      const key = document.querySelector('#provider-key').getBoundingClientRect();
      const actionsTop = document.querySelector('#provider-editor .prov-save-bar').getBoundingClientRect().top;
      const layout = { key: key.toJSON(), actionsTop, fields: fields.getBoundingClientRect().toJSON(), scrollTop: fields.scrollTop, scrollHeight: fields.scrollHeight, clientHeight: fields.clientHeight };
      check(`${label} Key can scroll fully above the fixed actions at ${width}x${height}: ${JSON.stringify(layout)}`, key.bottom <= actionsTop && key.height > 25);
    }
    await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeResizeWindow', args: [{ width: 1040, height: 560 }] });
    await delay(250);
  }
  try {
    await wait(() => document.querySelector('#captureBtn') && window.xwxDeck, 'production renderer');
    for (const [family, sample] of [['Katagami Round', 'Trace Deck'], ['Paper Mono', '128,492,040'], ['Noto Sans SC', '中文配置与模型']]) {
      const loaded = await document.fonts.load(`400 14px "${family}"`, sample);
      check(`native main window loads bundled ${family} glyphs offline`, loaded.length > 0 && loaded.every(face => face.status === 'loaded'));
    }
    check('native main window uses the confirmed sans fonts and retains monospace data tokens', getComputedStyle(document.body).fontFamily.includes('Katagami Round') && getComputedStyle(document.body).fontFamily.includes('Noto Sans SC') && getComputedStyle(document.documentElement).getPropertyValue('--mono').includes('Paper Mono'));
    // A CLI-launched macOS test instance can initially remain behind the user's
    // normal app. Keyboard-focus assertions require an actually activated window.
    await wait(() => document.hasFocus(), 'active native test window');
    check('native test window has actual keyboard focus before modal assertions', document.hasFocus());
    await wait(() => document.querySelector('#onboarding-setup .onboarding-panel[data-step="0"]'), 'full-window onboarding');
    const onboardingProviders = JSON.stringify(await window.xwxDeck.getProviders());
    const onboardingStep = () => Number(document.querySelector('#onboarding-setup .onboarding-panel')?.dataset.step);
    const checkOnboardingLayout = async step => {
      await wait(()=>document.querySelector(`#onboarding-setup .onboarding-panel[data-step="${step}"]`),'onboarding step '+step);
      for(const [width,height] of [[1040,560],[780,480]]) {
        await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeResizeWindow',args:[{width,height}]});await delay(300);
        const setup=document.querySelector('#onboarding-setup');
        const actions=[...setup.querySelectorAll('.onboarding-top button,.onboarding-start,.onboarding-foot button')].filter(button=>button.getBoundingClientRect().height>0);
        check(`onboarding step ${step} actions fit ${width}x${height}`,actions.length>=2 && actions.every(button=>{const r=button.getBoundingClientRect();const hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return r.top>=0&&r.bottom<=innerHeight&&r.left>=0&&r.right<=innerWidth&&(hit===button||button.contains(hit));}));
        check(`onboarding step ${step} focuses inside its modal at ${width}x${height}`,setup.contains(document.activeElement));
      }
    };
    await checkOnboardingLayout(0);
    check('welcome contains its title, start and skip actions without an obsolete detection footer', !!document.querySelector('.onboarding-hello h1') && !!document.querySelector('.onboarding-start') && !!document.querySelector('.onboarding-top .tour-skip') && !document.querySelector('.onboarding-foot'));
    const discovery = await window.xwxDeck.detectClientInstallations();
    check('native read-only client discovery is available', discovery.available);
    document.querySelector('.onboarding-start').click();
    await wait(()=>onboardingStep()===1||onboardingStep()===2,'welcome advances after background detection');
    if (onboardingStep()===1) {
      await wait(()=>onboardingStep()===2||!document.querySelector('.onboarding-status'),'client recommendations settled');
    }
    if (onboardingStep()===1) {
      await checkOnboardingLayout(1);
      const missing = ['codex','claude'].filter(id=>!discovery.clients.some(client=>client.id===id&&client.installed));
      check('recommendations show only missing ChatGPT and Claude clients', missing.length>0 && document.querySelectorAll('.onboarding-app').length===missing.length);
      document.querySelector('#onboarding-setup .onboarding-foot .btn.primary').click();
    }
    const importContinue = () => [...document.querySelectorAll('#onboarding-setup .onboarding-foot .configuration-import-actions .btn.primary')].find(button => !button.disabled && button.getBoundingClientRect().height > 0);
    await wait(()=>onboardingStep()===2&&importContinue(),'onboarding read-only import scan');
    await checkOnboardingLayout(2);
    await wait(()=>document.querySelector('.configuration-import-clients')?.getAttribute('aria-busy')==='false','import client discovery settled');
    const canonicalClient=id=>['codex-cli','claude-code'].includes(id)?(id==='codex-cli'?'codex':'claude'):id==='cursor-cli'?'cursor':id;
    const detectedClients=()=>[...document.querySelectorAll('[data-detected-client]')].map(client=>client.dataset.detectedClient).sort();
    const expectedClients=[...new Set(discovery.clients.filter(client=>client.installed&&client.modelManagement).map(client=>canonicalClient(client.id)))].sort();
    check('import step shows the actual read-only client detection without duplicate Desktop and CLI entries',JSON.stringify(detectedClients())===JSON.stringify(expectedClients));
    check('manageable clients default selected while unsupported clients stay disabled without writes', (await window.xwxDeck.getModelClients()).length===0 && [...document.querySelectorAll('[data-detected-client]')].every(client=>discovery.clients.some(item=>item.installed&&item.modelManagement!==false&&canonicalClient(item.id)===client.dataset.detectedClient) ? client.getAttribute('aria-pressed')==='true' : client.disabled&&client.getAttribute('aria-pressed')==='false') && getComputedStyle(document.querySelector('[data-detected-client="codex"] .provider-brand-icon')).filter==='none' && getComputedStyle(document.querySelector('[data-detected-client="codex"]')).backgroundColor!=='rgba(0, 0, 0, 0)');
    document.querySelector('[data-detected-client="codex"]').click(); await delay(50);
    check('explicit deselection mutes the client without writing settings', document.querySelector('[data-detected-client="codex"]').getAttribute('aria-pressed')==='false' && getComputedStyle(document.querySelector('[data-detected-client="codex"] .provider-brand-icon')).filter==='grayscale(1)' && (await window.xwxDeck.getModelClients()).length===0);
    document.querySelector('.configuration-import-refresh').click();
    await wait(()=>!document.querySelector('.configuration-import-refresh').disabled&&importContinue(),'combined client and configuration refresh');
    check('import recheck retains detected clients and configuration preview',JSON.stringify(detectedClients())===JSON.stringify(expectedClients)&&!!document.querySelector('.configuration-import-list'));
    check('rechecking preserves explicit client deselection',document.querySelector('[data-detected-client="codex"]').getAttribute('aria-pressed')==='false');
    check('client detection and import preview do not change services or activate a route',JSON.stringify(await window.xwxDeck.getProviders())===onboardingProviders);
    document.querySelector('#onboarding-setup .onboarding-foot > .btn').click();
    await wait(()=>onboardingStep()===0||onboardingStep()===1,'back from import preserves the conditional recommendation');
    const backStep=onboardingStep();
    check('back from import reaches welcome or still-missing recommendations',backStep===(discovery.clients.some(c=>c.installed)?0:1));
    document.querySelector(backStep===0?'.onboarding-start':'#onboarding-setup .onboarding-foot .btn.primary').click();
    await wait(()=>document.querySelector('#onboarding-setup .onboarding-panel[data-step="2"]') && importContinue(),'return to import');
    const continueButton = importContinue();
    const continueRect = continueButton.getBoundingClientRect();
    const continueHit = document.elementFromPoint(continueRect.x + continueRect.width / 2, continueRect.y + continueRect.height / 2);
    check('returned import continuation is visible in the shared footer and receives pointer input', continueHit === continueButton || continueButton.contains(continueHit));
    check('returning to import retains explicit client deselection',document.querySelector('[data-detected-client="codex"]').getAttribute('aria-pressed')==='false');
    for (const button of document.querySelectorAll('[data-detected-client]')) {
      const selected = ['codex','claude'].includes(button.dataset.detectedClient);
      if ((button.getAttribute('aria-pressed')==='true') !== selected) button.click();
    }
    await delay(50);
    document.querySelector('#onboarding-setup .configuration-import-actions .primary').click();
    await wait(()=>document.querySelector('.tour-root')&&!document.querySelector('#onboarding-setup'),'continue to real feature walkthrough');
    check('confirming client-only onboarding preserves providers and explicitly enrolls selected clients',JSON.stringify(await window.xwxDeck.getProviders())===onboardingProviders && JSON.stringify((await window.xwxDeck.getModelClients()).sort())===JSON.stringify(['claude','codex']));
    const guideTitles=['接入自己的 AI','给客户端选模型','需要时查看请求'];
    check('public onboarding starts at adding configuration and has three focused steps',document.querySelector('.tour-title').textContent===guideTitles[0]&&document.querySelectorAll('.tour-dots i').length===3);
    for(let index=0;index<guideTitles.length;index++) {
      await wait(()=>document.querySelector('.tour-root')?.dataset.tourIndex===String(index)&&!!document.querySelector('.tour-spotlight'),'guide spotlight '+index);
      check('onboarding explains the expected operation at step '+index,document.querySelector('.tour-title').textContent===guideTitles[index]);
      check('onboarding bubble fits the minimum window at step '+index,document.querySelector('.tour-bubble').getBoundingClientRect().bottom<=innerHeight&&document.querySelector('.tour-bubble').getBoundingClientRect().top>=0);
      document.querySelector('.tour-next').click();await delay(200);
    }
    await wait(()=>!document.querySelector('.tour-root'),'finish onboarding');
    check('onboarding completion records public identity and returns to models without activation',localStorage.getItem('xwx-deck.onboardingSeen')==='true'&&document.querySelector('.page.current').id==='page-models'&&!(await window.xwxDeck.getState()).tracingEnabled);
    await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeResizeWindow',args:[{width:1040,height:560}]});await delay(200);
    check('page identity', document.title === 'XwX Deck');
    check('native bridge', document.body.dataset.runtime === 'desktop');
    check('nonblank production renderer', document.querySelector('.rail [data-page="signal"]')?.getBoundingClientRect().height > 0 && document.querySelector('#captureBtn')?.getBoundingClientRect().height > 0);
    for(const section of ['models','trace','application'])localStorage.removeItem(`xwx-deck:settings:${section}:expanded:v1`);
    const fresh = await window.xwxDeck.getProviders();
    check('empty new-install connections', fresh.connections.length === 0 && fresh.selected.codex === null && fresh.selected.claude === null);
    for (const page of ['models', 'settings', 'signal']) {
      document.querySelector(`.rail [data-page="${page}"]`).click();
      await delay(400);
      check(`navigate ${page}`, document.querySelector(`.rail [data-page="${page}"]`).getAttribute('aria-current') === 'page');
    }
    check('XwXDeck tools and sync pages remain available', document.querySelector('.rail [data-page="tools"]') && document.querySelector('#page-tools') && document.querySelector('.rail [data-page="sync"]') && document.querySelector('#page-sync'));
    document.querySelector('.rail [data-page="tools"]').click();
    await wait(() => document.querySelector('#page-tools.current .tp-home'), 'tools home');
    const toolsHome = document.querySelector('#page-tools.current .tp-home');
    const toolCards = [...toolsHome.querySelectorAll('.tp-card')];
    const expectedTools = '文档转 Markdown|真机调试|HeroSMS';
    check('tools home shows the expected cards for this platform', toolCards.map(card => card.textContent.trim()).join('|') === expectedTools);
    toolCards[0].click();
    await wait(() => document.querySelector('#feishuLinksInput')?.getBoundingClientRect().height > 0, 'Feishu workspace');
    const docTabs = [...document.querySelectorAll('#tool-panel-excel .docmd-tabs [role="tab"]')];
    check('docs-to-markdown defaults to Feishu tab before Excel', docTabs.map(tab => tab.textContent.trim()).join('|') === '飞书文档|Excel 表格');
    docTabs[1]?.click();
    await wait(() => document.querySelector('#excelDropzone')?.getBoundingClientRect().height > 0, 'Excel workspace');
    const retiredDiagnostics = ['diagnoseCodexConversations', 'getCodexConversationDetail', 'cancelCodexConversationScan', 'setCodexConversationDiagnosticsActive', 'openCodexConversationPath'];
    check('renderer bridge has no conversation diagnostics methods', retiredDiagnostics.every(method => typeof window.xwxDeck[method] === 'undefined'));
    for (const method of retiredDiagnostics) {
      let rejected = false;
      try { await window.__TAURI__.core.invoke('pilot_rpc', { method, args: [{}] }); }
      catch (error) { rejected = String(error).includes('不支持的操作'); }
      check(`native rejects retired diagnostics RPC ${method}`, rejected);
    }
    document.querySelector('.rail [data-page="sync"]').click();
    await wait(() => document.querySelector('#profileForm')?.dataset.open === 'true', 'new sync profile settings');
    document.querySelector('#pfCancel').click(); await delay(100);
    check('cancel actually removes the sync form from layout', document.querySelector('#profileForm').getBoundingClientRect().height === 0);
    const plainSyncTab = document.querySelector('#profileSeg [role="tab"][aria-selected="true"]');
    const syncTabPadding = getComputedStyle(plainSyncTab);
    check('sync profile tabs use the common centered tab without retired menu or spinner spacing', plainSyncTab.dataset.slot === 'tabs-tab' && !plainSyncTab.querySelector('.seg-status-slot,.seg-name') && syncTabPadding.paddingLeft === syncTabPadding.paddingRight);
    document.querySelector('#profileSeg [role="tab"][aria-selected="true"]').click();
    await wait(() => document.querySelector('#profileForm')?.dataset.open === 'true', 'direct sync profile edit');
    check('sync profile opens directly without a duplicate operations menu', !document.querySelector('#profileSeg .seg-more') && !document.querySelector('#profileSeg [aria-haspopup="menu"]'));
    const syncName = document.querySelector('#pfName');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(syncName, '未保存的同步草稿');
    syncName.dispatchEvent(new Event('input', { bubbles: true })); await delay(100);
    document.querySelector('#profileSeg [role="tab"][aria-selected="true"]').click();
    await wait(() => document.querySelector('#profileForm')?.dataset.open === 'false', 'sync header saves and collapses');
    check('native sync header saves the edited configuration and collapses the form',
      (await window.xwxDeck.getSyncConfig()).profiles.some(profile => profile.name === '未保存的同步草稿'));
    document.querySelector('#profileSeg [role="tab"][aria-selected="true"]').click();
    await wait(() => document.querySelector('#profileForm')?.dataset.open === 'true', 'sync header reopens saved configuration');
    document.querySelector('.rail [data-page="tools"]').click(); await delay(100);
    document.querySelector('.rail [data-page="sync"]').click(); await delay(100);
    check('reopening the selected sync profile and navigating away preserve the open draft', document.querySelector('#pfName').value === '未保存的同步草稿');
    const sourcePicker = document.querySelector('[data-src-choose="0"]'), targetPicker = document.querySelector('#pfDstChoose'), srcList = document.querySelector('#srcList');
    const sourceRemove = document.querySelector('[data-src-rm="0"]');
    const sourceRect = sourcePicker.getBoundingClientRect(), removeRect = sourceRemove.getBoundingClientRect(), targetRect = targetPicker.getBoundingClientRect();
    check('native source and target share a framed directory control with non-overlapping aligned removal '+JSON.stringify({source:sourceRect.toJSON(),remove:removeRect.toJSON(),target:targetRect.toJSON()}), sourcePicker.classList.contains('dir-input') && targetPicker.classList.contains('dir-input') && Math.abs(sourceRect.top - removeRect.top) < 5 && Math.abs(sourceRect.height - targetRect.height) < 0.5 && removeRect.left >= sourceRect.right - 0.5 && Math.abs(removeRect.right - targetRect.right) < 1 && getComputedStyle(sourcePicker).borderTopStyle === 'solid');
    const syncAction=document.querySelector('.sync-actions .primary');
    check('sync primary action follows its label width with the shared 32px height',!!syncAction&&getComputedStyle(syncAction).minWidth!=='100px'&&Math.abs(syncAction.getBoundingClientRect().height-32)<.5&&syncAction.getBoundingClientRect().width<100);
    const directoryText = sourcePicker.querySelector('.dir-input-text'), originalDirectoryText = directoryText.textContent;
    directoryText.textContent = '/隔离验证长目录/'.repeat(80);
    const longRemoveRect = sourceRemove.getBoundingClientRect(), srcListRect = srcList.getBoundingClientRect();
    check('long native directory text uses a shrinking block with ellipsis without overflowing srcList or clipping removal '+JSON.stringify({scrollWidth:srcList.scrollWidth,clientWidth:srcList.clientWidth,removeRight:longRemoveRect.right,listRight:srcListRect.right}), getComputedStyle(directoryText).display === 'block' && getComputedStyle(directoryText).textOverflow === 'ellipsis' && directoryText.scrollWidth > directoryText.clientWidth && directoryText.getBoundingClientRect().right <= sourcePicker.getBoundingClientRect().right && srcList.scrollWidth <= srcList.clientWidth + 1 && longRemoveRect.right <= srcListRect.right + 0.5);
    directoryText.textContent = originalDirectoryText;
    const syncDelete = document.querySelector('#profileDel');
    const deleteColorProbe = document.createElement('span');
    deleteColorProbe.style.color = syncDelete.matches(':hover,:focus-visible') ? 'var(--danger)' : 'var(--quiet)';
    document.body.append(deleteColorProbe); const expectedDeleteColor = getComputedStyle(deleteColorProbe).color; deleteColorProbe.remove();
    check('sync deletion uses the shared quiet destructive action', syncDelete.classList.contains('configuration-destructive') && getComputedStyle(syncDelete).color === expectedDeleteColor);
    syncDelete.click();
    await wait(() => document.querySelector('[role="alertdialog"]'), 'named sync delete confirmation');
    check('sync delete confirmation states the profile and file impact', document.querySelector('[role="alertdialog"]').textContent.includes('已同步的文件不受影响'));
    document.querySelector('[role="alertdialog"] button:not(.danger):not(.primary)')?.click();
    if (document.querySelector('[role="alertdialog"]')) { document.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape',bubbles:true})); }
    await wait(() => !document.querySelector('[role="alertdialog"]'), 'cancel sync deletion');
    await wait(() => document.activeElement === syncDelete, 'restore sync deletion focus');
    check('cancelled sync deletion returns focus to its shared trigger', document.activeElement === syncDelete);
    document.querySelector('#pfCancel').click();
    const syncInitial = await window.xwxDeck.getSyncConfig();
    const setSyncName = async value => {
      const input = document.querySelector('#pfName');
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value);
      input.dispatchEvent(new Event('input', { bubbles: true })); await delay(100);
    };
    const syncTabs = () => [...document.querySelectorAll('#profileSeg [role="tab"]')];
    const switchSync = async index => {
      await wait(() => syncTabs()[index] && !syncTabs()[index].disabled, "sync draft profile becomes available");
      syncTabs()[index].click();
      await wait(() => syncTabs()[index].getAttribute('aria-selected') === 'true' && !syncTabs()[index].disabled, 'switch sync draft profile');
    };
    document.querySelector('#addProfile').click(); await delay(100);
    await setSyncName(syncInitial.profiles[0].name);
    document.querySelector('#pfSave').click();
    await wait(() => document.querySelector('#profileForm').dataset.open === 'false' && !document.querySelector('#pfSave').disabled, 'save same-name sync profile');
    const sameNameSync = await window.xwxDeck.getSyncConfig();
    check('same-name sync profiles save as separate stable IDs', sameNameSync.profiles.length === 2 && sameNameSync.profiles[0].id !== sameNameSync.profiles[1].id && sameNameSync.profiles[0].name === sameNameSync.profiles[1].name);
    syncTabs()[1].click(); await delay(100); await setSyncName('第二份同步草稿');
    await switchSync(0); await setSyncName('第一份同步草稿');
    await switchSync(1);
    check('switching same-name profiles restores the second independent draft', document.querySelector('#pfName').value === '第二份同步草稿');
    await switchSync(0);
    check('switching back restores the first draft without persisting either', document.querySelector('#pfName').value === '第一份同步草稿' && (await window.xwxDeck.getSyncConfig()).profiles.every(profile => profile.name === syncInitial.profiles[0].name));
    document.querySelector('#addProfile').click(); await delay(100); await setSyncName('保留的新配置草稿');
    await switchSync(1); document.querySelector('#pfSave').click();
    await wait(() => !document.querySelector('#pfSave').disabled && document.querySelector('#profileForm').dataset.open === 'false', 'save existing with pending sync profile');
    document.querySelector('#addProfile').click(); await delay(100);
    check('saving another sync profile leaves the new draft local and available', document.querySelector('#pfName').value === '保留的新配置草稿' && syncTabs().length === 3 && (await window.xwxDeck.getSyncConfig()).profiles.length === 2);
    document.querySelector('#pfCancel').click(); await delay(100);
    check('cancelling the pending sync profile keeps saved profiles and restores the saved selection', syncTabs().length === 2 && syncTabs()[1].getAttribute('aria-selected') === 'true' && (await window.xwxDeck.getSyncConfig()).profiles.length === 2);
    const syncSettings = document.querySelector('[aria-label="同步设置"]');
    syncSettings.click();
    await wait(() => document.querySelector('.side-panel[data-open]:has(.sync-settings-body)')?.getBoundingClientRect().right <= innerWidth + 0.5, 'sync settings slide settled');
    await wait(() => document.querySelector('.sync-settings-edit-toggle'), 'sync settings edit toggle rendered');
    document.querySelector('.sync-settings-edit-toggle').click();
    const targetInput = () => document.querySelector('[aria-label="目标模型 1"]');
    await wait(() => targetInput(), 'target model input rendered');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(targetInput(), 'Custom/Sync-Smoke');
    targetInput().dispatchEvent(new Event('input', { bubbles: true }));
    await delay(100);
    targetInput().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await wait(async () => (await window.xwxDeck.getSyncConfig()).modelMapping?.rules[0]?.target === 'Custom/Sync-Smoke', 'native manual target saved');
    const closeSyncSettings = () => document.querySelector('[aria-label="关闭同步设置"]');
    closeSyncSettings().click();
    await wait(() => !closeSyncSettings(), 'sync settings closed');
    syncSettings.click();
    await wait(() => document.querySelector('.sync-settings-edit-toggle'), 'sync settings edit toggle rendered after reopening');
    document.querySelector('.sync-settings-edit-toggle').click();
    await wait(() => document.querySelector('[aria-label="目标模型 1"]')?.value === 'Custom/Sync-Smoke', 'manual target persisted after reopening');
    check('sync settings saves a typed custom model ID through the native bridge and reads it back', true);
    await wait(() => document.querySelector('.sync-settings-reset'), 'sync settings reset action revealed in edit mode');
    document.querySelector('.sync-settings-reset').click();
    await wait(async () => !(await window.xwxDeck.getSyncConfig()).modelMapping, 'default sync mapping restored');
    closeSyncSettings().click();
    await wait(() => !closeSyncSettings(), 'sync settings closed after reset');
    document.querySelector('.rail [data-page="models"]').click();
    await wait(() => document.querySelector('#page-models').classList.contains('current'), 'models page visible');
    document.querySelector('[data-client-tab="codex"]').click();
    await wait(() => document.querySelector('[data-client-tab="codex"]').getAttribute('aria-selected') === 'true' && document.querySelector('#client-panel-codex').getBoundingClientRect().height > 0 && document.querySelector('#client-panel-claude').getBoundingClientRect().height === 0, 'selected client panel rendered');
    check('client tabs preserve separate model panels without a dropdown', document.querySelector('#client-panel-codex').getBoundingClientRect().height > 0 && document.querySelector('#client-panel-claude').getBoundingClientRect().height === 0 && !document.querySelector('#models-client'));
    check('all main settings sections default to expanded', ['model-config-content','trace-settings-content','application-settings-content'].every(id=>!document.getElementById(id).hidden));
    document.querySelector('.rail [data-page="settings"]').click(); await delay(100);
    document.querySelector('[aria-controls="model-config-content"]').click();
    document.querySelector('[aria-controls="trace-settings-content"]').click();
    document.querySelector('.rail [data-page="models"]').click(); await delay(100);
    document.querySelector('.models-manage-clients').click();
    await wait(() => document.querySelector('#configuration-clients [data-client-download="opencode"]'), 'client manager');
    check('client management opens at one level without expanding settings', document.querySelectorAll('[role=dialog]:not([data-position])').length===1 && document.querySelector('#page-models').classList.contains('current') && document.querySelector('#model-config-content').hidden);
    check('merged desktop and CLI have no duplicate manager entries', !document.querySelector('#configuration-clients [data-client-download="codex-cli"]') && !document.querySelector('#configuration-clients [data-client-download="claude-code"]'));
    check('client directory retains download entries independently of model management', ['cursor','vscode','trae','cline','antigravity-cli','openchamber','t3-code','deepseek-harness'].every(id=>document.querySelector(`#configuration-clients [data-client-download="${id}"]`)));
    check('installed but unmanaged OpenCode stays muted while saved ChatGPT enrollment is normal', document.querySelector('[data-client-download="opencode"]').dataset.unconfigured==='true'&&!document.querySelector('[data-client-download="codex"]').dataset.unconfigured);
    check('unmanaged client icons are grayscale and saved clients retain their brand color',getComputedStyle(document.querySelector('[data-client-download="opencode"] .provider-brand-icon')).filter==='grayscale(1)'&&getComputedStyle(document.querySelector('[data-client-download="codex"] .provider-brand-icon')).filter==='none');
    document.querySelector('[data-client-download="trae"]').click(); await delay(100);
    check('download-only product retains its links without an add-to-model action',document.querySelector('#configuration-clients .setup-card-link')?.href==='https://www.trae.cn/download'&&!document.querySelector('#configuration-clients .configuration-client-actions'));
    document.querySelector('#configuration-clients [data-client-download="opencode"]').click();
    await wait(() => document.querySelector('.configuration-client-actions .btn.primary')?.disabled === false, 'isolated installed client');
    check('client details offer the explicit add action', document.querySelector('.configuration-client-actions .btn.primary').textContent === '添加到模型页');
    document.querySelector('.configuration-client-actions .btn.primary').click();
    await wait(() => !document.querySelector('[role=dialog]:not([data-position])') && document.querySelector('[data-client-tab="opencode"]')?.getAttribute('aria-selected')==='true', 'added client');
    check('adding an installed client immediately creates and selects its model tab without changing service', (await window.xwxDeck.getModelClients()).includes('opencode') && (await window.xwxDeck.getProviders()).selected.codex === fresh.selected.codex);
    check('new client opens its model panel', document.querySelector('#client-panel-opencode').getBoundingClientRect().height>0);
    await wait(()=>document.querySelector('#client-panel-opencode [aria-label="OpenCode 使用的模型服务"]')?.disabled===false,'native client route interface');
    check('native bridge exposes actual route read and write instead of a download fallback',typeof window.xwxDeck.getClientRoute==='function'&&typeof window.xwxDeck.setClientRoute==='function'&&!!document.querySelector('#client-panel-opencode [aria-label="选择模型"]'));
    document.querySelector('[data-client-tab="codex"]').click(); await delay(150);
    check('an unregistered direct route never creates an implicit official account option', document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]').textContent === '选择模型服务');
    document.querySelector('[data-client-tab="claude"]').click(); await delay(150);
    check('Claude Desktop remains in the shared Claude panel', document.querySelector('#client-panel-claude').textContent.includes('Desktop'));

    document.querySelector('.rail [data-page="signal"]').click(); await delay(200);
    if (document.documentElement.dataset.platform === 'darwin') {
      check('one native macOS title bar with no duplicate web title', !document.querySelector('.titlebar') && !document.querySelector('button.wc'));
      check('content begins below the native title bar without an empty row', document.querySelector('.app.native-frame')?.firstElementChild?.getBoundingClientRect().top === 0);
    }
    else check('Windows custom titlebar controls', document.querySelector('button.wc'));
    const wasCollapsed = document.body.dataset.sidebar === 'collapsed';
    document.querySelector('#railToggle').click(); await delay(150);
    check('toggle sidebar', (document.body.dataset.sidebar === 'collapsed') !== wasCollapsed);
    document.querySelector('#railToggle').click(); await delay(150);
    check('restore sidebar', (document.body.dataset.sidebar === 'collapsed') === wasCollapsed);
    document.querySelector('.rail [data-page="settings"]').click(); await delay(300);
    const applicationFold=document.querySelector('[aria-controls="application-settings-content"]');
    applicationFold.click(); await delay(100);
    check('Application folds without exposing extra cards or controls', document.querySelector('#application-settings-content').hidden);
    applicationFold.click(); await delay(100);
    const automaticUpdates=document.querySelector('#automaticUpdatesToggle');
    automaticUpdates.click();
    await wait(()=>automaticUpdates.getAttribute('aria-checked')==='false'&&!automaticUpdates.disabled, 'automatic updates disabled');
    check('automatic updates saved through the native switch', (await window.xwxDeck.getState()).automaticUpdates===false);
    automaticUpdates.click();
    await wait(()=>automaticUpdates.getAttribute('aria-checked')==='true'&&!automaticUpdates.disabled, 'automatic updates restored');
    const languageBounds=document.querySelector('#applicationLanguage').getBoundingClientRect();
    check('language value stays compact and has no permanent border', languageBounds.height <= 28 && getComputedStyle(document.querySelector('#applicationLanguage')).borderTopWidth === '0px');
    document.querySelector('.rail-btn[data-page="signal"]')?.click();
    await wait(() => document.querySelector('#page-signal.current'));
    document.querySelector('#appearanceTriggerIdle').click();
    await wait(() => document.querySelector('#appearanceDrawer[data-open]'));
    const dark = document.querySelector('#themeToggle');
    check('existing theme control', dark);
    dark.click(); await delay(600);
    check('theme via visible control', document.documentElement.dataset.theme === 'night');
    const runtime = await window.xwxDeck.getState();
    check('native theme authoritative', runtime.theme === 'night');
    document.querySelector('#appearanceClose').click();
    document.querySelector('.rail-btn[data-page="settings"]')?.click();
    await wait(() => document.querySelector('#page-settings.current'));
    check('Trace default 1 GB and automatic cleanup', runtime.traceWarningGB === 1 && runtime.traceAutoCleanup);
    document.querySelector('[aria-controls="trace-settings-content"]').click(); await delay(150);
    await wait(() => getComputedStyle(document.querySelector('.trace-storage-limit')).textDecorationStyle === 'dashed', 'Trace capacity style ready');
    check('Trace capacity has an editable dashed underline', getComputedStyle(document.querySelector('.trace-storage-limit')).textDecorationStyle === 'dashed');
    document.querySelector('.trace-storage-limit').click(); await delay(100);
    check('clicking capacity opens the focused GB editor', document.activeElement?.id === 'traceWarningGB');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(document.querySelector('#traceWarningGB'), '2');
    document.querySelector('#traceWarningGB').dispatchEvent(new Event('input', { bubbles: true })); await delay(100);
    document.querySelector('#traceWarningGB').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); await delay(200);
    check('cancelled capacity editing preserves saved retention and cleanup', (await window.xwxDeck.getState()).traceWarningGB === 1 && (await window.xwxDeck.getState()).traceAutoCleanup);
    document.querySelector('.trace-storage-limit').click(); await delay(100);
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(document.querySelector('#traceWarningGB'), '2048');
    document.querySelector('#traceWarningGB').dispatchEvent(new Event('input', { bubbles: true })); await delay(100);
    document.querySelector('#traceWarningGB').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    for (let i=0;i<50 && (await window.xwxDeck.getState()).traceWarningGB !== 2048;i++) await delay(100);
    check('capacity above 1 TB saves on Enter without clearing automatic cleanup', (await window.xwxDeck.getState()).traceWarningGB === 2048 && (await window.xwxDeck.getState()).traceAutoCleanup);
    await window.xwxDeck.setTraceStoragePolicy({ limitGB: 1 });

    document.querySelector('.rail-btn[data-page="signal"]')?.click();
    await wait(() => document.querySelector('#page-signal.current'));
    document.querySelector('#appearanceTriggerIdle').click();
    await wait(() => document.querySelector('#appearanceDrawer[data-open] #themeToggle'), 'appearance reopens');
    document.querySelector('#themeToggle').click(); await delay(600);
    document.querySelector('#appearanceClose').click();
    document.querySelector('.rail-btn[data-page="settings"]')?.click();
    await wait(() => document.querySelector('#page-settings.current'));
    check('theme restored', document.documentElement.dataset.theme === 'day');
    if(navigator.platform.startsWith('Win')){
      await window.xwxDeck.openDataFolder();
      check('Windows data folder launcher completes without elevation or a command shell',true);
      await window.xwxDeck.openLogFolder();
      check('Windows log folder launcher completes without elevation or a command shell',true);
    }
    check('Trace settings no longer expose index repair', !document.querySelector('#trace-settings-content #inspectTraceIndex'));
    document.querySelector('#repairCenterTrigger').click();
    await wait(() => document.querySelector('#repairCenterSheet #inspectTraceIndex'), 'unified repair sheet');
    await wait(() => document.querySelector('#repairCenterSheet').getBoundingClientRect().right <= innerWidth + 0.5, 'repair panel animation settled');
    const repairButtons = [...document.querySelectorAll('.repair-action-button, .repair-reset-button')];
    check('repair action buttons share a consistent compact size and short labels', repairButtons.every(button => Math.abs(button.getBoundingClientRect().width - 80) < .5 && Math.abs(button.getBoundingClientRect().height - 32) < .5 && ['检查', '开始体检', '反馈', '恢复', '重置'].includes(button.textContent.trim())) || (() => { throw Error(JSON.stringify(repairButtons.map(button => ({ text: button.textContent, width: button.getBoundingClientRect().width, height: button.getBoundingClientRect().height })))); })());
    const repairSections = [...document.querySelectorAll('#repairCenterSheet .repair-center-body > section')];
    check('repair sections share a consistent 16px vertical gap', repairSections.length >= 3 && repairSections.slice(1).every((section, index) => Math.abs(section.getBoundingClientRect().top - repairSections[index].getBoundingClientRect().bottom - 16) < 1));
    document.querySelector('#inspectTraceIndex').click();
    await wait(() => document.querySelector('#repairCenterSheet').textContent.includes('暂无记录。'), 'empty Trace inspection');
    check('manual index inspection lives in Repair and healthy data never offers a repair', !document.querySelector('#applyTraceIndexRepair'));
    document.querySelector('#repairCenterClose').click();
    await wait(() => !document.querySelector('#repairCenterSheet'), 'repair panel closed');

    document.querySelector('#repairCenterTrigger').click(); await delay(200);
    check('repair center uses spacing without header, section or panel dividers', getComputedStyle(document.querySelector('#repairCenterSheet .side-panel-header')).borderBottomWidth === '0px' && getComputedStyle(document.querySelector('#repairCenterSheet')).borderLeftWidth === '0px' && [...document.querySelectorAll('.repair-action-section, .repair-notices, .repair-notice')].every(element => getComputedStyle(element).borderTopWidth === '0px' && getComputedStyle(element).borderBottomWidth === '0px'));
    document.querySelector('#repairCenterClose').click();
    await wait(() => !document.querySelector('#repairCenterSheet'), 'reopened repair panel closed');
    check('navigation has no horizontal or vertical dividers', !document.querySelector('.rail-sep') && getComputedStyle(document.querySelector('.rail')).borderRightWidth === '0px');
    const context = await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeContext', args: [] });
    const toastTitles=()=>[...document.querySelectorAll('[data-slot="toast-title"]')].filter(title=>!title.closest('[aria-hidden="true"]'));
    const toastByTitle=text=>toastTitles().find(title=>title.textContent===text)?.closest('[data-position]');
    const toastTitle=()=>toastTitles()[0]?.textContent;
    const dismissToasts=async()=>{for(let n=0;n<30&&toastTitle();n++){for(const title of toastTitles())title.closest('[data-position]').querySelector('[data-slot="toast-close"]')?.click();await delay(300);}};
    await dismissToasts();
    const publishNotice=notice=>window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeNotice',args:[notice]});
    await publishNotice({message:'隔离通知一',description:('这是一段需要完整阅读的恢复说明，路径与具体原因应保持可读。'.repeat(60))+'\n恢复说明末尾',type:'error',persistent:true,action:'repair',secondaryAction:'models'});
    await publishNotice({message:'隔离通知二',type:'info'});
    await publishNotice({message:'隔离通知三',type:'warning'});
    await wait(()=>toastTitles().length===3,'native stacked notices');
    check('native uses the existing stack without a Next operation',!document.querySelector('[data-slot="toast-next"]')&&toastByTitle('隔离通知一')&&toastByTitle('隔离通知二')&&toastByTitle('隔离通知三'));
    const recovery=toastByTitle('隔离通知一');
    const toastContent=recovery.querySelector('[data-slot="toast-description"]').parentElement.parentElement;
    check('native Toast retains complete long copy and both recovery actions',toastContent.scrollHeight>toastContent.clientHeight&&getComputedStyle(toastContent).overflowY==='auto'&&recovery.querySelector('[data-slot="toast-secondary-action"]')&&recovery.querySelector('[data-slot="toast-description"]').textContent.endsWith('恢复说明末尾'));
    document.querySelector('.rail [data-page="sync"]').click();await delay(100);document.querySelector('.rail [data-page="settings"]').click();await delay(100);
    check('navigation retains stacked recovery feedback without a top dock',toastByTitle('隔离通知一')&&!document.querySelector('.connection-notice'));
    await dismissToasts();
    for(const [message,type] of [['隔离动画等待','error'],['同时显示一','info'],['同时显示二','warning'],['动画之后的完整通知','info']])await publishNotice({message,type,persistent:message==='隔离动画等待'});
    await wait(()=>toastTitles().length===3,'native animation recovery fixture');
    const endingRoot=toastByTitle('隔离动画等待');
    const stalledStyle=document.createElement('style');stalledStyle.textContent='@keyframes xwxdeck-smoke-stalled { from { outline-offset:0px } to { outline-offset:1px } }';document.head.append(stalledStyle);
    endingRoot.style.animation='xwxdeck-smoke-stalled 1s linear infinite';endingRoot.querySelector('[data-slot="toast-close"]').click();
    await wait(()=>!!toastByTitle('动画之后的完整通知'),'native stack escapes unfinished animation');
    check('native unfinished animation cannot block overflow or remove another notification',endingRoot.getAttribute('aria-hidden')==='true'&&toastTitles().length===3);
    endingRoot.style.animation='none';stalledStyle.remove();await dismissToasts();
    if (context.upstream) {
      check('configuration entry shares the model configuration row while folded', document.querySelector('#provider-add').parentElement === document.querySelector('[aria-controls="model-config-content"]').parentElement && document.querySelector('#model-config-content').hidden && document.querySelector('#provider-add').getBoundingClientRect().height > 0 && !document.querySelector('.model-config-subheading') && !document.querySelector('.configuration-page-head'));
      document.querySelector('#provider-add').click(); await delay(200);
      check('configuration category header stays free of search controls and tab divider', !document.querySelector('.configuration-header input[type=search]') && getComputedStyle(document.querySelector('.configuration-tabs')).borderBottomWidth === '0px');
      check('client list shows full choices without a search field', !document.querySelector('#configuration-clients input[type=search]') && !!document.querySelector('#configuration-clients [data-client-download=opencode]'));
      check('four configuration categories use one tab row', document.querySelectorAll('.configuration-header .configuration-tabs [role=tab]').length===4 && document.querySelector('#configuration-services-tab').textContent==='API 服务');
      check('pointer opening focuses the dialog without a heavy outline on the selected tab', document.activeElement.id === 'add-configuration-dialog' && getComputedStyle(document.querySelector('#configuration-services-tab')).outlineStyle === 'none');
      check('one configuration dialog with services selected by default', document.querySelectorAll('[role="dialog"]:not([data-position])').length === 1 && document.querySelector('#configuration-services-tab').getAttribute('aria-selected') === 'true');
      check('initial service grid contains icon and name for every preset', document.querySelectorAll('.configuration-grid [data-service]').length === 32 && [...document.querySelectorAll('.configuration-grid [data-service]')].every(button => button.querySelector('.provider-brand-icon')));
      const configurationBounds = document.querySelector('.configuration-dialog').getBoundingClientRect();
      for (const category of ['accounts', 'saved', 'clients', 'services']) {
        document.querySelector(`#configuration-${category}-tab`).click(); await delay(100);
        const bounds = document.querySelector('.configuration-dialog').getBoundingClientRect();
        check(`${category} configuration tab preserves dialog position and size`, ['x','y','width','height'].every(key => Math.abs(bounds[key] - configurationBounds[key]) < 1));
      }
      const emptyApiChoice = document.querySelector('[data-service=deepseek]'), customChoice = document.querySelector('[data-service=custom]');
      check('confirmed missing API configuration is muted but enabled; custom and import actions keep normal colors', emptyApiChoice.dataset.unconfigured === 'true' && !emptyApiChoice.disabled && !customChoice.dataset.unconfigured && !document.querySelector('.configuration-import-entry').dataset.unconfigured && getComputedStyle(emptyApiChoice).color !== getComputedStyle(customChoice).color && getComputedStyle(emptyApiChoice.querySelector('.provider-brand-icon')).opacity === '0.7');
      check('API cards use the same monochrome unconfigured rule without added borders',getComputedStyle(emptyApiChoice.querySelector('.provider-brand-icon')).filter==='grayscale(1)'&&getComputedStyle(emptyApiChoice).borderTopWidth==='0px');
      const originalImportPreview = window.xwxDeck.previewConfigurationImport, originalImportFile = window.xwxDeck.chooseConfigurationImportFile, originalImportApply = window.xwxDeck.importConfigurations;
      const importRequests = [], fileRequests = [];
      const importFixture = { targetDigest:'ui-fixture-digest', sources:[
        {source:'magpie',name:'Magpie',path:'/isolated/providers.json',found:true,error:'',items:[{fingerprint:'import-new',name:'Imported service',baseUrl:'https://fixture.example/v1',adapter:'openai',status:'new',reason:''}]},
        {source:'cc-switch',name:'CC Switch',path:'/isolated/cc-switch.db',found:true,error:'',items:[{fingerprint:'import-existing',name:'Existing service',baseUrl:'https://existing.example/v1',adapter:'openai',status:'existing',reason:''},{fingerprint:'import-new',name:'Duplicate service',baseUrl:'https://fixture.example/v1',adapter:'openai',status:'duplicate',reason:''}]},
        {source:'claude',name:'Claude CLI',path:'/isolated/settings.json',found:false,error:'',items:[]}
      ]};
      window.xwxDeck.previewConfigurationImport = async input => { fileRequests.push(input); await delay(120); return importFixture; };
      window.xwxDeck.chooseConfigurationImportFile = async () => '/isolated/manual.json';
      window.xwxDeck.importConfigurations = async input => { importRequests.push(input); return {providers:await window.xwxDeck.getProviders(),added:['ui-fixture']}; };
      document.querySelector('.configuration-import-entry').click();
      await wait(() => document.querySelector('.configuration-import input[type=checkbox]') && !document.querySelector('.configuration-import-refresh').disabled, 'flat import list');
      await wait(()=>document.querySelector('.configuration-import-clients')?.getAttribute('aria-busy')==='false','card import discovery');
      check('card import clearly marks already managed clients and leaves new clients selectable',document.querySelector('[data-detected-client="codex"]').getAttribute('aria-pressed')==='false' && document.querySelector('[data-detected-client="codex"]').title==='已纳入客户端管理' && document.querySelector('[data-detected-client="codex"]').disabled && document.querySelector('[data-detected-client="qwen-code"]').getAttribute('aria-pressed')==='true');
      check('import managed and selected clients retain normal brand colors without a selection border',!document.querySelector('.configuration-client-check')&&getComputedStyle(document.querySelector('[data-detected-client="codex"] .provider-brand-icon')).filter==='none'&&getComputedStyle(document.querySelector('[data-detected-client="qwen-code"] .provider-brand-icon')).filter==='none'&&getComputedStyle(document.querySelector('[data-detected-client="codex"]')).borderTopWidth==='0px');
      document.querySelector('[data-detected-client="qwen-code"]').click(); await delay(50);
      check('card client deselection is pending until confirmation',document.querySelector('[data-detected-client="qwen-code"]').getAttribute('aria-pressed')==='false' && !(await window.xwxDeck.getModelClients()).includes('qwen-code'));
      for (const button of document.querySelectorAll('[data-detected-client]')) if (button.getAttribute('aria-pressed')==='true') button.click();
      await delay(50);
      check('import is a single titled task without configuration tabs or a return link', document.querySelectorAll('[role=dialog]:not([data-position])').length === 1 && !document.querySelector('.configuration-header .configuration-tabs') && document.querySelector('.configuration-header').textContent.includes('导入配置') && !document.querySelector('.configuration-back'));
      check('import lists unique detected configurations with inline sources and no missing-source placeholders', document.querySelectorAll('.configuration-import-item').length === 2 && document.querySelectorAll('.configuration-import input[type=checkbox]').length === 1 && !document.querySelector('.configuration-import').textContent.includes('Claude CLI') && [...document.querySelectorAll('.configuration-import-source-label')].map(item=>item.textContent).join(',')==='Magpie,CC Switch');
      // Preserve the current draft while exercising long-list geometry.
      const shortImportItems=importFixture.sources[0].items;
      importFixture.sources[0].items=Array.from({length:36},(_,index)=>({...shortImportItems[0],fingerprint:'layout-'+index,name:'Layout fixture '+index}));
      document.querySelector('.configuration-import-refresh').click();
      await wait(()=>document.querySelectorAll('.configuration-import-item').length===37&&!document.querySelector('.configuration-import-refresh').disabled,'long saved-tab import');
      for(const [width,height] of [[1040,560],[780,480]]) {
        const viewport=await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeResizeWindow',args:[{width,height,viewport:{width:innerWidth,height:innerHeight}}]});
        await wait(()=>Math.abs(window.innerWidth-viewport.width)<1&&Math.abs(window.innerHeight-viewport.height)<1,'import content viewport '+JSON.stringify(viewport));
        await delay(100);
        const popup=document.querySelector('#add-configuration-dialog').getBoundingClientRect();
        const actions=document.querySelector('.configuration-import-actions').getBoundingClientRect();
        const body=document.querySelector('.configuration-import-body');
        const toolbar=document.querySelector('.configuration-import-toolbar');
        const file=toolbar.querySelector('.provider-text-action').getBoundingClientRect();
        const help=toolbar.querySelector('.configuration-import-help-trigger').getBoundingClientRect();
        const refresh=toolbar.querySelector('.configuration-import-refresh').getBoundingClientRect();
        check('import keeps long list scrollable and footer visible '+width,body.scrollHeight>body.clientHeight&&body.getBoundingClientRect().bottom<=actions.top&&actions.bottom<popup.bottom&&actions.height>30);
        check('import help stays beside file import while refresh stays at the right '+width,
          help.left >= file.right && help.left - file.right <= 8 && refresh.left - help.right > 20
          && Math.abs((file.top+file.height/2)-(help.top+help.height/2))<2
          && Math.abs((file.top+file.height/2)-(refresh.top+refresh.height/2))<2);
      }
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeResizeWindow',args:[{width:1040,height:560}]});
      importFixture.sources[0].items=shortImportItems;
      document.querySelector('.configuration-import-refresh').click();
      await wait(()=>document.querySelectorAll('.configuration-import-item').length===2&&!document.querySelector('.configuration-import-refresh').disabled,'restore short import');
      const cancelImport = document.querySelector('.configuration-import-actions .btn:not(.primary)'), primaryImport = document.querySelector('.configuration-import-actions .primary');
      check('every detected configuration starts unchecked and cannot import without explicit selection', !document.querySelector('.configuration-import input[type=checkbox]').checked && primaryImport.disabled);
      document.querySelector('.configuration-import input[type=checkbox]').click(); await delay(50);
      check('white Cancel and primary Import share one bottom action row', cancelImport.textContent==='取消' && primaryImport.textContent==='导入' && Math.abs(cancelImport.getBoundingClientRect().top-primaryImport.getBoundingClientRect().top)<1 && getComputedStyle(cancelImport).backgroundColor!==getComputedStyle(primaryImport).backgroundColor);
      document.querySelector('.configuration-import input[type=checkbox]').click();
      document.querySelector('.configuration-import-refresh').click();
      await wait(() => document.querySelector('.configuration-refresh-spinner'), 'import refresh progress');
      check('refresh immediately shows disabled spinning progress', document.querySelector('.configuration-import-refresh').disabled && !!document.querySelector('.configuration-refresh-spinner'));
      await wait(() => !document.querySelector('.configuration-import-refresh').disabled, 'import rescan');
      check('rechecking preserves a deliberately unchecked configuration', !document.querySelector('.configuration-import input[type=checkbox]').checked && document.querySelector('.configuration-import-actions .primary').disabled);
      document.querySelector('[aria-label="文件说明"]').click(); await delay(150);
      check('file help names original files and honestly excludes unsupported backup formats', document.querySelector('.configuration-import-help')?.textContent.includes('providers.json') && document.querySelector('.configuration-import-help')?.textContent.includes('CC Switch SQL 备份'));
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})); await delay(200);
      check('Escape closes only file help and preserves the import task', !document.querySelector('.configuration-import-help') && !!document.querySelector('.configuration-import'));
      document.querySelector('.configuration-import-toolbar .provider-text-action').click();
      await wait(() => fileRequests.at(-1)?.sources?.some(source=>source.path==='/isolated/manual.json'), 'auto-detected manual file');
      await wait(() => !document.querySelector('.configuration-import-refresh').disabled, 'manual file preview');
      check('manual file uses format detection and never imports before confirmation', fileRequests.at(-1).sources.at(-1).source==='auto' && importRequests.length===0);
      document.querySelector('.configuration-import-actions .btn:not(.primary)').click(); await delay(100);
      check('Cancel restores the configuration directory and keyboard focus without writing', !!document.querySelector('.configuration-header .configuration-tabs') && document.activeElement===document.querySelector('.configuration-import-entry') && importRequests.length===0 && (await window.xwxDeck.getProviders()).connections.length===0);
      document.querySelector('.configuration-import-entry').click();
      await wait(() => document.querySelector('.configuration-import input[type=checkbox]') && !document.querySelector('.configuration-import-refresh').disabled,'reopened import');
      check('reopening import defaults detected clients on while configurations stay unchecked',[...document.querySelectorAll('[data-detected-client]')].some(button=>button.getAttribute('aria-pressed')==='true') && !document.querySelector('.configuration-import input[type=checkbox]').checked);
      for (const button of document.querySelectorAll('[data-detected-client]')) if (button.getAttribute('aria-pressed')==='true') button.click();
      await delay(50);
      check('reopening import still requires an explicit configuration selection', document.querySelector('.configuration-import-actions .primary').disabled && !document.querySelector('.configuration-import input[type=checkbox]').checked);
      document.querySelector('.configuration-import input[type=checkbox]').click(); await delay(50);
      document.querySelector('.configuration-import-actions .primary').click();
      await wait(() => !document.querySelector('.configuration-import'),'confirmed import');
      check('confirmation sends only selected eligible fingerprints and the reviewed digest', importRequests.length===1 && importRequests[0].fingerprints.join(',')==='import-new' && importRequests[0].targetDigest==='ui-fixture-digest');
      await wait(() => document.activeElement===document.querySelector('.configuration-import-entry'), 'successful import restores keyboard focus');
      check('successful import restores focus to its management entry', document.activeElement===document.querySelector('.configuration-import-entry'));
      check('successful import reports a compact success notification', document.querySelector('[data-slot=toast-title]')?.textContent==='已导入 1 个配置与账号');
      document.querySelector('[data-slot=toast-close]').click();
      await wait(() => !document.querySelector('[data-slot=toast-title]'), 'import notification dismissed');
      window.xwxDeck.previewConfigurationImport=originalImportPreview; window.xwxDeck.chooseConfigurationImportFile=originalImportFile; window.xwxDeck.importConfigurations=originalImportApply;
      document.querySelector('.configuration-import-entry').click();
      await wait(()=>document.querySelector('[data-detected-client="qwen-code"]')?.disabled===false && !document.querySelector('.configuration-import-refresh').disabled,'real card enrollment');
      check('newly detected client is preselected for confirmation',document.querySelector('[data-detected-client="qwen-code"]').getAttribute('aria-pressed')==='true');
      for (const button of document.querySelectorAll('[data-detected-client]')) if (button.dataset.detectedClient!=='qwen-code' && button.getAttribute('aria-pressed')==='true') button.click();
      await delay(50);
      document.querySelector('.configuration-import-actions .primary').click();
      await wait(()=>!document.querySelector('.configuration-import'),'real client-only card confirmation');
      check('card confirmation enrolls the client in the real registry without changing services or enabling Trace',(await window.xwxDeck.getModelClients()).includes('qwen-code') && (await window.xwxDeck.getProviders()).connections.length===0 && !(await window.xwxDeck.getState()).tracingEnabled);
      await wait(()=>toastByTitle('已添加 1 个客户端'),'client enrollment notification');
      toastByTitle('已添加 1 个客户端').querySelector('[data-slot=toast-close]').click();
      await wait(()=>!document.querySelector('[data-slot=toast-title]'),'enrollment notification dismissed');
      await wait(() => document.querySelector('[data-service=deepseek]')?.disabled===false,'service directory ready after import');
      document.querySelector('[data-service="deepseek"]').click(); await delay(200);
      check('selection replaces grid with list and configuration in same dialog', document.querySelectorAll('[role="dialog"]:not([data-position])').length === 1 && document.querySelector('.configuration-list') && document.querySelector('#provider-url')?.value === 'https://api.deepseek.com');
      check('visible production connection form without column or action dividers', document.querySelector('#provider-editor').getBoundingClientRect().height > 0 && getComputedStyle(document.querySelector('.configuration-content.has-detail .configuration-directory')).borderRightWidth === '0px' && getComputedStyle(document.querySelector('.configuration-detail .prov-save-bar')).borderTopWidth === '0px');
      check('empty Key has no reveal button', !document.querySelector('.secret-input-visibility'));
      check('default configuration fields are name URL and Key only', document.querySelectorAll('#provider-editor input').length === 3 && !document.querySelector('#provider-adapter') && document.querySelector('#provider-key').type === 'password');
      await checkEditorLayout('new configuration');
      if(document.documentElement.dataset.platform==='win32') {
        const invalidKey=document.querySelector('#provider-key'),beforeInvalid=JSON.stringify(await window.xwxDeck.getProviders()),invalidEvents=[];
        const observeInvalid=event=>{if(event.target===invalidKey)invalidEvents.push(event.defaultPrevented);};document.addEventListener('invalid',observeInvalid,true);
        document.querySelector('#provider-editor').requestSubmit();
        const validationTitle=invalidKey.validationMessage.replace(/[。.]\s*$/u,'');
        await wait(()=>toastByTitle(validationTitle),'designed form validation notice');document.removeEventListener('invalid',observeInvalid,true);
        check('Windows form validation uses application Toast instead of a native bubble',invalidEvents.length===1&&invalidEvents[0]&&!!toastByTitle(validationTitle));
        check('invalid form keeps its draft and focuses the field without saving',document.activeElement===invalidKey&&JSON.stringify(await window.xwxDeck.getProviders())===beforeInvalid&&!!document.querySelector('#provider-editor'));
        await dismissToasts();
      }
      const fill = async (id, value) => {
        const field = document.querySelector(id);
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, value);
        field.dispatchEvent(new Event('input', { bubbles: true })); await delay(150);
      };
      document.querySelector('[data-service="ollama"]').click(); await delay(150);
      check('local service prefill allows an empty Key without exposing protocol fields', document.querySelector('#provider-url').value === 'http://127.0.0.1:11434/v1' && !document.querySelector('#provider-key').required && document.querySelector('#provider-key').value === '' && document.querySelector('#provider-editor').checkValidity());
      document.querySelector('[data-service="deepseek"]').click(); await delay(150);
      await fill('#provider-name', 'Retained_Draft'); await fill('#provider-key', 'isolated-draft-key');
      document.querySelector('[data-service="kimi"]').click(); await delay(150);
      check('second preset is prefilled independently', document.querySelector('#provider-url').value === 'https://api.moonshot.cn/v1' && document.querySelector('#provider-key').value === '');
      document.querySelector('[data-service="deepseek"]').click(); await delay(150);
      check('switching providers retains unsaved name and key', document.querySelector('#provider-name').value === 'Retained_Draft' && document.querySelector('#provider-key').value === 'isolated-draft-key');
      const opened = []; const openWebsite = window.xwxDeck.openSetupWebsite;
      window.xwxDeck.openSetupWebsite = async site => { opened.push(site); };
      document.querySelector('.provider-key-heading .provider-text-action').click(); await delay(150);
      check('official key shortcut invokes the approved preset entry', opened.at(-1) === 'deepseek');
      document.querySelector('#configuration-accounts-tab').click(); await delay(150);
      check('subscriptions start in the same platform directory as other configuration tabs', !!document.querySelector('#configuration-accounts .configuration-grid') && !document.querySelector('#configuration-accounts .configuration-detail'));
      document.querySelector('[data-subscription-service=chatgpt]').click(); await delay(150);
      await wait(() => document.querySelector('.subscription-login-button') && !document.querySelector('.subscription-login-button').disabled, 'native account registry read');
      await wait(() => document.querySelector('[data-subscription-service=chatgpt]')?.dataset.unconfigured === 'true', 'confirmed empty subscription readiness');
      const signedOutCard=document.querySelector('[data-subscription-service=chatgpt]'),mutedProbe=document.createElement('span');
      mutedProbe.style.color='var(--ink)';document.body.append(mutedProbe);
      await wait(() => getComputedStyle(signedOutCard).color === getComputedStyle(mutedProbe).color, 'selected signed-out subscription color transition settles');
      const signedOutIcon=signedOutCard.querySelector('.provider-brand-icon'),mutedEvidence={selected:signedOutCard.getAttribute('aria-pressed'),disabled:signedOutCard.disabled,color:getComputedStyle(signedOutCard).color,expected:getComputedStyle(mutedProbe).color,iconFilter:signedOutIcon?getComputedStyle(signedOutIcon).filter:''};mutedProbe.remove();
      check('selected signed-out subscription uses selected text color, keeps a muted icon and stays actionable '+JSON.stringify(mutedEvidence), mutedEvidence.selected==='true' && !mutedEvidence.disabled && mutedEvidence.color===mutedEvidence.expected && (!signedOutIcon || mutedEvidence.iconFilter.includes('grayscale')));
      check('empty subscriptions show the sign-in action without redundant desktop or empty-state instructions', !document.querySelector('.subscription-empty') && !document.querySelector('#configuration-accounts').textContent.includes('请在桌面应用中添加订阅账号'));
      check('subscriptions use flat native account panel without key fields', document.querySelectorAll('[role=dialog]:not([data-position])').length===1 && !document.querySelector('#configuration-accounts input[type=password]') && !document.querySelector('.subscription-login-button').disabled);
      const visibleLogin = () => [...document.querySelectorAll('#configuration-accounts .subscription-login-button')].find(button => button.getBoundingClientRect().height > 0);
      const accountTab = name => [...document.querySelectorAll('#configuration-accounts [role=tab]')].find(tab => tab.textContent === name);
      const emptyAccounts = await window.xwxDeck.getSubscriptionAccounts();
      check('official account entry reflects actual CLI discovery without opening authorization', visibleLogin().textContent === (emptyAccounts.officialLoginInstalled === false ? '安装 Codex CLI' : '添加账号'));
      check('ChatGPT uses two authorization tabs in one card', !!accountTab('官方账号登录') && !!accountTab('API 授权') && !document.querySelector('#configuration-accounts .official-chatgpt-account'));
      const accountSnapshot = window.xwxDeck.getSubscriptionAccounts, usageRefresh = window.xwxDeck.refreshSubscriptionUsage, routingSave = window.xwxDeck.setSubscriptionRouting;
      const accountPolicy = id => ({ strategy:'exhaust', fixedAccountId:'', excludedAccountIds:[], accountOrder:[id] });
      const fixtureAccounts = { supported:true, officialLoginInstalled:true, accounts:[
        { id:'official-chatgpt', label:'林青', email:'official@example.test', platform:'chatgpt', authKind:'official', accountKey:'synthetic-identity', externalLogin:true, status:'connected', quotaDetails:{httpStatus:200,windows:[{limitId:'codex',window:'primary_window',remainingPercent:77,usedPercent:23,windowSeconds:604800,resetsAt:1792240103}]} },
        { id:'ui-api-fixture', label:'测试 API', email:'api@example.test', platform:'chatgpt', authKind:'api', status:'connected', quotaError:'API HTTP 401', quota:{remainingPercent:33} }
      ], routing:{'chatgpt-official':accountPolicy('official-chatgpt'),chatgpt:accountPolicy('ui-api-fixture')} };
      window.xwxDeck.getSubscriptionAccounts = async () => fixtureAccounts;
      window.xwxDeck.refreshSubscriptionUsage = async () => fixtureAccounts;
      window.xwxDeck.setSubscriptionRouting = async input => { fixtureAccounts.routing[input.platform] = input.policy; return fixtureAccounts; };
      // The panel reads one snapshot per activation, so re-enter the tab to load the fixture.
      document.querySelector('#configuration-services-tab').click(); await delay(200);
      document.querySelector('#configuration-accounts-tab').click(); await delay(200);
      document.querySelector('[data-subscription-service=chatgpt]').click(); await delay(200);
      await wait(() => document.querySelector('[data-account-id="official-chatgpt"] .account-disclosure'), 'official account rendered');
      check('official allowance defaults to collapsed', document.querySelector('[data-account-id="official-chatgpt"] .account-disclosure').getAttribute('aria-expanded')==='false' && !document.querySelector('[data-account-id="official-chatgpt"] [role=meter]'));
      document.querySelector('[data-account-id="official-chatgpt"] .account-disclosure').click();
      await wait(() => document.querySelector('[data-account-id="official-chatgpt"] [role=meter]'), 'official allowance expanded');
      check('official account shows its name and actual allowance without a separate legacy card', document.querySelector('[data-account-id="official-chatgpt"] .subscription-account-identity strong').textContent==='林青' && document.querySelector('[data-account-id="official-chatgpt"] [role=meter]').getAttribute('aria-valuenow')==='77');
      check('official quota shows reset date and common strategy control without invented plan labels', document.querySelector('#configuration-accounts .quota-reset').textContent.includes('重置') && !!document.querySelector('#configuration-accounts .chatgpt-policy .xwx-choice-trigger') && !document.querySelector('#configuration-accounts .subscription-account-avatar') && !document.querySelector('#configuration-accounts').textContent.includes('当前账号'));
      document.querySelector('[aria-label="林青 的更多操作"]').click();
      await wait(() => [...document.querySelectorAll('[role=menuitem]')].some(item => item.textContent==='退出登录'), 'shared official login exposes explicit logout');
      check('shared official login has a user-controlled logout action', [...document.querySelectorAll('[role=menuitem]')].some(item => item.textContent==='退出登录'));
      document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
      await wait(() => !document.querySelector('[role=menuitem]'), 'close account menu without signing out');
      accountTab('API 授权').click();
      await wait(() => document.querySelector('[data-account-id="ui-api-fixture"]'), 'API authorization tab');
      check('API authorization has its own account and add action', document.querySelector('[data-account-id="ui-api-fixture"] strong').textContent==='测试 API' && visibleLogin().textContent==='添加授权');
      check('API tab never borrows official quota or exposes WHAM refresh, usage links or stale API errors', !document.querySelector('#configuration-accounts [role=meter]') && !document.querySelector('#configuration-accounts [aria-label="刷新额度"]') && !document.querySelector('#configuration-accounts .subscription-usage-link') && !document.querySelector('#configuration-accounts').textContent.includes('API HTTP 401'));
      accountTab('官方账号登录').click();
      await wait(() => document.querySelector('[data-account-id="official-chatgpt"] [role=meter]'), 'official tab retained');
      check('switching authorization tabs preserves the official identity and quota', document.querySelector('[data-account-id="official-chatgpt"] [role=meter]').getAttribute('aria-valuenow')==='77');
      window.xwxDeck.getSubscriptionAccounts = accountSnapshot; window.xwxDeck.refreshSubscriptionUsage = usageRefresh; window.xwxDeck.setSubscriptionRouting = routingSave;
      const reopenAccounts = async platform => {
        document.querySelector('#configuration-services-tab').click(); await delay(200);
        document.querySelector('#configuration-accounts-tab').click(); await delay(200);
        document.querySelector(`[data-subscription-service="${platform}"]`).click(); await delay(200);
      };
      await reopenAccounts('chatgpt');
      await wait(() => !document.querySelector('#configuration-accounts [data-account-id="official-chatgpt"]'), 'native account snapshot restored after UI fixture');

      document.querySelector('[data-subscription-service="grok"]').click(); await delay(150);
      const grokInstalled = (await window.xwxDeck.getSubscriptionAccounts()).grokInstalled !== false;
      check('Grok account action matches actual official CLI discovery', document.querySelector('.subscription-login-button').textContent.trim() === (grokInstalled ? '添加账号' : '安装 Grok Build'));
      check('subscription directory contains only implemented account sign-ins, never API presets', document.querySelectorAll('[data-subscription-service]').length === 6 && [...document.querySelectorAll('[data-subscription-service]')].every(button => ['chatgpt', 'grok', 'copilot', 'claude', 'cursor', 'kiro'].includes(button.dataset.subscriptionService)) && !document.querySelector('#configuration-accounts input[type=password]'));
      for (const platform of ['grok', 'copilot', 'claude', 'cursor']) {
        document.querySelector(`[data-subscription-service="${platform}"]`).click();
        await wait(() => document.querySelector('.subscription-login-button'), platform+' account entry');
        const accountButton = document.querySelector('.subscription-login-button');
        check(`${platform} account entry uses the common add action or required official installation`, /^(添加账号|安装 )/.test(accountButton.textContent.trim()));
        check(`${platform} empty registry has no dead refresh or usage shortcut`, !document.querySelector('#configuration-accounts .subscription-usage-link') && !document.querySelector('#configuration-accounts [aria-label="刷新额度"]'));
      }
      check('Cursor offers the common add account action with its approved dashboard available for recovery', document.querySelector('.subscription-login-button').textContent.trim()==='添加账号' && !document.querySelector('.subscription-login-button').disabled && window.xwxDeck.setupWebsites['subscription-cursor-usage'] === 'https://cursor.com/dashboard');
      check('new account registry has no placeholder connected accounts', (await window.xwxDeck.getSubscriptionAccounts()).accounts.length===0);
      const renameAccount = window.xwxDeck.renameSubscriptionAccount;
      let fixtureLabel = '工作账号', fixturePlatform = 'cursor', fixtureQuota = {remainingPercent:77,resetsAt:1792240103}, fixtureQuotaError;
      const renamedSnapshot = () => ({ supported:true, accounts:[{id:'ui-fixture',label:fixtureLabel,email:fixturePlatform+'@example.test',platform:fixturePlatform,status:'connected',quota:fixtureQuota,quotaError:fixtureQuotaError}], routing:{[fixturePlatform]:accountPolicy('ui-fixture')} });
      window.xwxDeck.getSubscriptionAccounts = async () => renamedSnapshot();
      window.xwxDeck.refreshSubscriptionUsage = async () => renamedSnapshot();
      window.xwxDeck.renameSubscriptionAccount = async input => { fixtureLabel=input.label; return window.xwxDeck.getProviders(); };
      const fixtureIdentityMatches = () => {
        const email = fixturePlatform+'@example.test';
        const name = fixtureLabel.trim() || email;
        const identity = document.querySelector('[data-account-id="ui-fixture"] .account-disclosure strong');
        return identity?.textContent === name && identity.title === (email === name ? name : `${name}\n${email}`);
      };
      for (const platform of ['grok','copilot','claude','cursor']) {
        fixturePlatform=platform; fixtureQuota={remainingPercent:77,resetsAt:1792240103}; fixtureQuotaError=undefined;
        await reopenAccounts(platform);
        await wait(fixtureIdentityMatches, platform+' account name and email hint');
        check(`${platform} account keeps its visible name and hover email without a duplicate email row`, fixtureIdentityMatches() && document.querySelector('[data-account-id="ui-fixture"] .account-disclosure').textContent.trim() === fixtureLabel);
        check(`${platform} allowance defaults to collapsed`, document.querySelector('[data-account-id="ui-fixture"] .account-disclosure').getAttribute('aria-expanded')==='false' && !document.querySelector('[data-account-id="ui-fixture"] [role=meter]'));
        document.querySelector('[data-account-id="ui-fixture"] .account-disclosure').click();
        await wait(() => document.querySelector('[data-account-id="ui-fixture"] .account-quota [role=meter]'), platform+' allowance');
        check(`${platform} actual aggregate allowance has a reset date and no duplicate website`, document.querySelector('[data-account-id="ui-fixture"] [role=meter]').getAttribute('aria-valuenow')==='77' && document.querySelector('[data-account-id="ui-fixture"] .quota-reset').textContent.includes('重置') && !document.querySelector('#configuration-accounts .subscription-usage-link') && !!document.querySelector('#configuration-accounts .chatgpt-policy .xwx-choice-trigger'));
        const disclosure=document.querySelector('[data-account-id="ui-fixture"] .account-disclosure'); disclosure.click();
        await wait(()=>!document.querySelector('[data-account-id="ui-fixture"] .account-quota'),platform+' collapse');
        disclosure.click(); await wait(()=>document.querySelector('[data-account-id="ui-fixture"] .account-quota [role=meter]'),platform+' expand');
        fixtureQuota=undefined; fixtureQuotaError='isolated allowance failure';
        document.querySelector('#configuration-accounts [aria-label="刷新额度"]').click();
        await wait(()=>document.querySelectorAll('#configuration-accounts .subscription-usage-link').length===1 && document.querySelector('#configuration-accounts').textContent.includes(fixtureQuotaError),platform+' visible usage recovery');
        const usageLink=document.querySelector('#configuration-accounts .subscription-usage-link'); usageLink.click();
        await wait(()=>opened.at(-1)===`subscription-${platform}-usage`,platform+' approved usage page');
        check(`${platform} missing allowance exposes one correct recovery link and no invented meter`, usageLink.href===window.xwxDeck.setupWebsites[`subscription-${platform}-usage`] && !document.querySelector('[data-account-id="ui-fixture"] [role=meter]'));
      }
      const openRename=async()=>{
        document.querySelector(`[aria-label="${fixtureLabel} 的更多操作"]`).click();
        await wait(()=>[...document.querySelectorAll('[role=menuitem]')].some(item=>item.textContent===`重命名 ${fixtureLabel}`),'rename menu');
        [...document.querySelectorAll('[role=menuitem]')].find(item=>item.textContent===`重命名 ${fixtureLabel}`).click();
        await wait(()=>document.querySelector('[aria-label="账号名称"]'),'rename form');
      };
      check('account identity is an allowance disclosure with rename only in the menu', !document.querySelector('.subscription-rename-trigger') && !!document.querySelector('[data-account-id="ui-fixture"] .account-disclosure'));
      await openRename(); await fill('[aria-label="账号名称"]', '个人账号');
      document.querySelector('[aria-label="保存账号名称"]').click();
      await wait(() => fixtureLabel === '个人账号' && fixtureIdentityMatches() && !document.querySelector('.subscription-rename input'), 'account rename saved with email hint');
      check('menu rename saves the same identity and email hint and returns to the disclosure', fixtureLabel === '个人账号' && fixtureIdentityMatches() && !!document.querySelector('[data-account-id="ui-fixture"] .account-disclosure'));
      await openRename(); document.querySelector('[aria-label="账号名称"]').dispatchEvent(new KeyboardEvent('keydown', { key:'Escape', bubbles:true }));
      await wait(()=>!document.querySelector('.subscription-rename input'),'cancel rename');
      check('Escape cancels account rename without closing configuration or losing the name and email hint', document.querySelectorAll('[role=dialog]:not([data-position])').length === 1 && fixtureIdentityMatches());
      window.xwxDeck.getSubscriptionAccounts = accountSnapshot; window.xwxDeck.renameSubscriptionAccount = renameAccount; window.xwxDeck.refreshSubscriptionUsage = usageRefresh;

      document.querySelector('#configuration-clients-tab').click(); await delay(150);
      document.querySelector('[data-client-download="codex"]').click(); await delay(150);
      check('downloads render in same dialog with mirrors collapsed', document.querySelectorAll('[role="dialog"]:not([data-position])').length === 1 && [...document.querySelectorAll('#configuration-clients details')].every(item => !item.open));
      document.querySelector('#configuration-clients .setup-card-link').click(); await delay(150);
      check('official client website shortcut preserved', opened.at(-1) === 'codex' && window.xwxDeck.setupWebsites.codex === 'https://learn.chatgpt.com/docs/app');
      check('Harness retains its official download without being implicitly enrolled', !!document.querySelector('[data-client-download="deepseek-harness"]') && !(await window.xwxDeck.getModelClients()).includes('deepseek-harness') && window.xwxDeck.setupWebsites['download-deepseek-harness'] === 'https://deepseek.com/harness/');
      document.querySelector('[data-client-download="deepseek-harness"]').click(); await delay(150);
      const originalDirectoryPicker = window.xwxDeck.chooseDirectory, originalInspection = window.xwxDeck.inspectClientInstallation;
      try {
        const locationAction = document.querySelector('.configuration-client-location');
        check('uninstalled Harness offers a quiet manual location action without enrollment', !!locationAction && locationAction.classList.contains('control-ghost') && ['transparent', 'rgba(0, 0, 0, 0)'].includes(getComputedStyle(locationAction).borderTopColor) && document.querySelector('.configuration-client-actions .btn.primary').disabled);
        window.xwxDeck.chooseDirectory = async () => null;
        document.querySelector('.configuration-client-location').click(); await delay(150);
        check('native picker cancellation keeps Harness unavailable', document.querySelector('.configuration-client-actions .btn.primary').disabled);
        window.xwxDeck.chooseDirectory = async options => { if (options.kind !== 'client') throw Error('wrong picker kind'); return 'E:/isolated/synthetic-Harness'; };
        window.xwxDeck.inspectClientInstallation = async input => ({ location: input.location, installed: true, modelManagement: true });
        document.querySelector('.configuration-client-location').click();
        await wait(() => !document.querySelector('.configuration-client-actions .btn.primary').disabled, 'read-only manual Harness inspection');
        check('pending manual location enables confirmation without coloring or saving the client', document.querySelector('[data-client-download="deepseek-harness"]').dataset.unconfigured === 'true' && !(await window.xwxDeck.getModelClients()).includes('deepseek-harness'));
      } finally { window.xwxDeck.chooseDirectory = originalDirectoryPicker; window.xwxDeck.inspectClientInstallation = originalInspection; }
      document.querySelector('[data-client-download="codex"]').click(); await delay(150);
      document.querySelector('#configuration-clients details').open = true;
      document.querySelector('#configuration-clients [aria-label="Windows ARM64 国内镜像下载（第三方）"]').click(); await delay(150);
      check('explicit Windows ARM64 mirror remains independent of host', opened.at(-1) === 'chatgpt-windows-arm64-mirror');
      for (const [product, client, label] of [['codex', 'codex-cli', 'Codex CLI'], ['claude', 'claude-code', 'Claude Code CLI'], ['gemini-cli', 'gemini-cli', 'Gemini CLI']]) {
        document.querySelector(`[data-client-download="${product}"]`).click(); await delay(150);
        const links = document.querySelector('#configuration-clients');
        check(`${client} keeps its official installation within its product page without commands`, !links.querySelector('code') && (product === client || [...links.querySelectorAll('h4')].some(heading => heading.textContent === label)));
        links.querySelector(`[aria-label="${label} 安装说明"]`).click(); await delay(100);
        check(`${client} opens its own official installation page`, opened.at(-1) === `download-${client}`);
      }
      for (const client of ['opencode']) {
        document.querySelector(`[data-client-download="${client}"]`).click(); await delay(100);
        check(`${client} labels the Desktop download and does not show commands`, document.querySelector('#configuration-clients .setup-card-download-version-heading h4').textContent.includes('Desktop') && [...document.querySelectorAll('#configuration-clients .setup-card-download-version-heading h4')].some(heading => heading.textContent.includes('CLI')) && !document.querySelector('#configuration-clients code'));
        const mac = [...document.querySelectorAll('#configuration-clients details')].find(item => item.querySelector('summary').textContent.startsWith('Mac'));
        mac.open = true;
        const link = mac.querySelector('.setup-card-link');
        check(`${client} downloads a Desktop DMG rather than a CLI archive`, link.href.endsWith('.dmg'));
        link.click(); await delay(100);
        check(`${client} preserves explicitly selected Apple Silicon download`, opened.at(-1) === `${client}-mac-arm64-download`);
      }
      document.querySelector('[data-client-download="qwen-code"]').click();
      await wait(() => document.querySelector('#configuration-clients [aria-label="Qwen Code CLI 安装说明"]'), 'Qwen Code official installation guide');
      check('Qwen Code has one actual CLI installation entry without an invented Desktop or duplicate groups', !document.querySelector('#configuration-clients details') && document.querySelectorAll('#configuration-clients .setup-card-download-groups').length === 1 && document.querySelector('#configuration-clients h4').textContent === 'Qwen Code CLI');
      const qwenWebsite = document.querySelector('#configuration-clients [aria-label="Qwen Code CLI 安装说明"]');
      check('Qwen Code CLI links to its official installation website', qwenWebsite.href === 'https://qwen.ai/qwencode');
      qwenWebsite.click();
      await wait(() => opened.at(-1) === 'download-qwen-code', 'Qwen Code official website action');
      check('Qwen Code opens its approved official website', opened.at(-1) === 'download-qwen-code');
      window.xwxDeck.openSetupWebsite = openWebsite;
      document.querySelector('#configuration-services-tab').click(); await delay(150);
      document.querySelector('[data-service="deepseek"]').click(); await delay(150);
      check('download navigation retains service draft', document.querySelector('#provider-name').value === 'Retained_Draft');
      check('nonempty Key has one accessible reveal control and starts masked', document.querySelector('#provider-key').type === 'password' && document.querySelectorAll('.secret-input-visibility').length === 1 && document.querySelector('.secret-input-visibility').getAttribute('aria-label') === '显示 Key' && document.querySelector('.secret-input-visibility').getAttribute('aria-controls') === 'provider-key');
      const maskedKey = document.querySelector('#provider-key');
      const maskedKeySize = getComputedStyle(maskedKey).fontSize;
      await document.fonts.load('500 13px "Deck Secret Mask"','\u2022\u25cf');
      const keyStyle=getComputedStyle(maskedKey);
      await document.fonts.load(`${keyStyle.fontWeight} ${keyStyle.fontSize} ${keyStyle.fontFamily}`,'\u20220');
      const keyCanvas=document.createElement('canvas').getContext('2d');
      keyCanvas.font=`${keyStyle.fontWeight} ${keyStyle.fontSize} ${keyStyle.fontFamily}`;
      const maskMetrics=keyCanvas.measureText('\u2022'), digitMetrics=keyCanvas.measureText('0');
      const reportedMaskHeight=maskMetrics.actualBoundingBoxAscent+maskMetrics.actualBoundingBoxDescent;
      // WebKit may clamp a glyph's negative descent. Inspect its painted ink
      // rather than treating that baseline-relative metric as the disc height.
      const inkScale=Math.max(1,Math.min(3,devicePixelRatio));
      keyCanvas.canvas.width=keyCanvas.canvas.height=64*inkScale;
      keyCanvas.scale(inkScale,inkScale);
      keyCanvas.font=`${keyStyle.fontWeight} ${keyStyle.fontSize} ${keyStyle.fontFamily}`;
      keyCanvas.fillText('\u2022',10,32);
      const ink=keyCanvas.getImageData(0,0,keyCanvas.canvas.width,keyCanvas.canvas.height);
      let firstInk=ink.height,lastInk=-1;
      for(let y=0;y<ink.height;y++)for(let x=0;x<ink.width;x++)if(ink.data[(y*ink.width+x)*4+3]){firstInk=Math.min(firstInk,y);lastInk=y;}
      const maskHeight=lastInk<0?0:(lastInk-firstInk+1)/inkScale;
      const nominalMaskHeight=parseFloat(keyStyle.fontSize)*.3;
      keyMetrics={fontSize:keyStyle.fontSize,fontFamily:keyStyle.fontFamily,nominalMaskHeight,maskHeight,reportedMaskHeight,maskAdvance:maskMetrics.width,digitAdvance:digitMetrics.width,devicePixelRatio};
      // Windows can round ascent and descent independently to ink pixels.
      // Retain bounds that reject both the former tiny and oversized glyphs.
      check('bundled Key mask paints a readable glyph with the same advance as the revealed digit',keyStyle.fontFamily.includes('Deck Secret Mask')&&maskHeight>=Math.floor(nominalMaskHeight)&&maskHeight<=Math.ceil(nominalMaskHeight)+1&&Math.abs(maskMetrics.width-digitMetrics.width)<.1);
      check('hidden Key retains its exact synthetic character count', maskedKey.value === 'isolated-draft-key' && maskedKey.value.length === 18);
      document.querySelector('.secret-input-visibility').click(); await delay(100);
      check('revealing Key keeps character count, input size and typography unchanged', maskedKey.value.length === 18 && getComputedStyle(maskedKey).fontSize === maskedKeySize);
      check('reveal shows the retained Key without submitting or closing the editor', document.querySelector('#provider-key').type === 'text' && document.querySelector('#provider-key').value === 'isolated-draft-key' && document.querySelector('.secret-input-visibility').type === 'button' && document.querySelector('.secret-input-visibility').getAttribute('aria-pressed') === 'true' && document.querySelector('.secret-input-visibility').getAttribute('aria-label') === '隐藏 Key' && !!document.querySelector('#provider-editor'));
      document.querySelector('.secret-input-visibility').click(); await delay(100);
      check('second click masks Key', document.querySelector('#provider-key').type === 'password' && document.querySelector('.secret-input-visibility').getAttribute('aria-pressed') === 'false');
      for(let n=0;n<10;n++){
        document.querySelector('.secret-input-visibility').click(); await delay(100);
        const field=document.querySelector('#provider-key').getBoundingClientRect();
        const eye=document.querySelector('.secret-input-visibility').getBoundingClientRect();
        check('Key reveal toggle '+(n+1)+' stays centered inside its input', Math.abs((eye.top+eye.height/2)-(field.top+field.height/2))<1 && eye.top>=field.top && eye.bottom<=field.bottom && document.querySelector('#provider-key').value==='isolated-draft-key');
      }
      document.querySelector('.secret-input-visibility').click(); await delay(100);
      document.querySelector('[data-service="kimi"]').click(); await delay(150);
      check('switching to an empty draft removes reveal control', document.querySelector('#provider-key').value === '' && !document.querySelector('.secret-input-visibility'));
      document.querySelector('[data-service="deepseek"]').click(); await delay(150);
      check('switching back preserves Key but masks it again', document.querySelector('#provider-key').type === 'password' && document.querySelector('#provider-key').value === 'isolated-draft-key');
      document.querySelector('.secret-input-visibility').click(); await delay(100);
      document.querySelector('[aria-label="关闭添加配置"]').click(); await delay(150);
      document.querySelector('#provider-add').click(); await delay(150);
      document.querySelector('[data-service="deepseek"]').click(); await delay(150);
      check('close and reopen retains draft while masking key', document.querySelector('#provider-name').value === 'Retained_Draft' && document.querySelector('#provider-key').value === 'isolated-draft-key' && document.querySelector('#provider-key').type === 'password');
      document.querySelector('[data-service="qwen-coding"]').click(); await delay(150);
      check('Coding Plan has its dedicated URL and no exposed protocol picker', document.querySelector('#provider-url').value === 'https://coding.dashscope.aliyuncs.com/v1' && !document.querySelector('#provider-adapter'));
      const validate = window.xwxDeck.validateProvider; let validations = 0;
      window.xwxDeck.validateProvider = async args => { validations++; return validate(args); };
      await fill('#provider-url', context.upstream);
      await fill('#provider-key', 'sk-sp-isolated-fixture');
      document.querySelector('#provider-editor button[type="submit"]').click();
      await wait(() => document.querySelector('#provider-edit-Bailian_Coding'), 'Coding Plan local persistence');
      await delay(300);
      const plan = (await window.xwxDeck.getProviders()).connections[0];
      check('Coding Plan persists explicit profile and Chat protocol without automatic test messages', plan.providerPreset === 'qwen-coding-plan' && plan.adapter === 'chat-completions' && plan.baseUrl === context.upstream && validations === 0);
      window.xwxDeck.validateProvider = validate;
      await wait(() => !document.querySelector('[role=dialog]:not([data-position])'), 'Coding Plan save closes the card');
      await wait(() => document.querySelector('[data-slot=toast-title]')?.textContent==='已添加配置「Bailian_Coding」', 'named Coding Plan add feedback');
      check('adding a Coding Plan closes the card and names the saved configuration', document.activeElement.id==='provider-add');
      document.querySelector('[data-slot=toast-close]').click(); await wait(() => !document.querySelector('[data-slot=toast-title]'), 'Coding Plan feedback dismissed');
      await window.xwxDeck.deleteProvider(plan.id);
      document.querySelector('#provider-add').click(); await delay(150);
      check('reopening starts at complete service grid', document.querySelector('#configuration-services .configuration-grid') && !document.querySelector('#configuration-services .configuration-detail'));
      document.querySelector('[data-service="custom"]').click(); await delay(150);
      check('custom form has name URL and key with the accepted explicit protocol choice', !document.querySelector('.provider-advanced') && !document.querySelector('#provider-adapter') && document.querySelectorAll('#provider-editor input:not([type="hidden"]):not([aria-hidden="true"])').length===3 && document.querySelector('#provider-protocol'));
      // The following scenarios verify third-party direct restoration. Retaining
      // official login intentionally restores the original official route.
      check('new native configuration retains official login by default', (await window.xwxDeck.getCodexEnhancements()).preserveOfficialLogin === true);
      await window.xwxDeck.updateCodexEnhancements({ preserveOfficialLogin: false });
      await fill('#provider-name', 'Native_Test');
      await fill('#provider-url', context.upstream);
      await fill('#provider-key', 'isolated-test-key');
      const saveProvider = window.xwxDeck.saveProvider;
      let rejectSave, saveCalls = 0;
      window.xwxDeck.saveProvider = async () => { saveCalls++; return new Promise((_, reject) => { rejectSave=reject; }); };
      document.querySelector('#provider-editor button[type="submit"]').click();
      await wait(() => document.querySelector('#provider-editor button[type="submit"]')?.textContent==='保存中…', 'pending configuration save feedback');
      check('pending save remains visible and blocks duplicate submissions and dismissal', document.querySelector('#provider-editor button[type="submit"]').disabled && document.querySelector('.configuration-close').disabled && document.querySelector('#provider-name').disabled);
      document.querySelector('#provider-editor').dispatchEvent(new Event('submit',{bubbles:true,cancelable:true})); await delay(100);
      check('repeated submit cannot write the same configuration twice',saveCalls===1);
      rejectSave(new Error('isolated save failure'));
      await wait(() => document.querySelector('#provider-editor button[type="submit"]')?.disabled===false, 'failed save becomes retryable');
      check('failed save keeps the card and every draft field for retry', document.querySelector('#provider-name').value==='Native_Test' && document.querySelector('#provider-url').value===context.upstream && document.querySelector('#provider-key').value==='isolated-test-key');
      await wait(() => document.querySelector('[data-slot=toast-title]')?.textContent==='保存模型服务失败','save failure feedback');
      document.querySelector('[data-slot=toast-close]').click(); await wait(() => !document.querySelector('[data-slot=toast-title]'),'save failure dismissed');
      window.xwxDeck.saveProvider=saveProvider;
      document.querySelector('#provider-editor button[type="submit"]').click();
      await wait(() => document.querySelector('#provider-edit-Native_Test'), 'persisted connection in existing UI');
      check('save connection via visible form', (await window.xwxDeck.getProviders()).connections[0].displayName === 'Native_Test');
      await wait(() => !document.querySelector('[role=dialog]:not([data-position])'), 'new configuration save closes the card');
      await wait(() => document.querySelector('[data-slot=toast-title]')?.textContent==='已添加配置「Native_Test」','named new configuration feedback');
      await wait(() => document.activeElement.id==='provider-add','new configuration restores list focus');
      check('new configuration returns to the list and restores focus without claiming connection test success', document.activeElement.id==='provider-add');
      document.querySelector('[data-slot=toast-close]').click(); await wait(() => !document.querySelector('[data-slot=toast-title]'),'new configuration feedback dismissed');
      if (document.querySelector('#model-config-content').hidden) document.querySelector('[aria-controls="model-config-content"]').click();
      await delay(200);
      const disclosure = document.querySelector('#provider-edit-Native_Test');
      disclosure.click();
      await wait(() => !!document.querySelector('[data-saved-provider="Native_Test"]'), 'saved configuration opens from its list row');
      await fill('#provider-url',context.upstream+'/');
      document.querySelector('#provider-editor button[type="submit"]').click();
      await wait(() => !document.querySelector('[role=dialog]:not([data-position])'),'edited configuration save closes the card');
      await wait(() => document.querySelector('[data-slot=toast-title]')?.textContent==='已保存配置「Native_Test」','named edited configuration feedback');
      await wait(() => document.activeElement.id==='provider-edit-Native_Test','edited configuration restores list row focus');
      check('editing returns focus to its list row',document.activeElement.id==='provider-edit-Native_Test');
      document.querySelector('[data-slot=toast-close]').click(); await wait(() => !document.querySelector('[data-slot=toast-title]'),'edit feedback dismissed');
      disclosure.click(); await wait(()=>!!document.querySelector('#provider-url'),'reopen saved configuration');
      check('successful save clears the draft and reopens normalized persisted values',document.querySelector('#provider-url').value===context.upstream);
      check('saved connection uses the shared manager without inline expansion', document.querySelectorAll('#provider-editor').length===1 && !disclosure.hasAttribute('aria-expanded') && document.querySelector('#configuration-saved-tab[aria-selected="true"]'));
      await checkEditorLayout('saved configuration');
      check('maintenance has quiet header checks and deletion, and matching sidebar actions', !!document.querySelector('#provider-models-tab') && !!document.querySelector('.prov-save-bar .configuration-destructive') && !document.querySelector('#providerList .provider-menu-trigger') && [...document.querySelectorAll('.configuration-management-actions button')].every(button=>button.className==='configuration-choice') && !document.querySelector('.provider-advanced'));
      await wait(() => document.querySelector('#provider-models-tab')?.disabled === false, 'saved configuration is ready to manage');
      document.querySelector('#provider-models-tab').click();
      await wait(() => document.querySelector('#provider-read-models') && !document.querySelector('#provider-editor'), 'model management replaces the configuration form');
      check('checks open in the same card and replace the form', !!document.querySelector('#provider-read-models') && !document.querySelector('#provider-editor') && document.querySelectorAll('[role=dialog]:not([data-position])').length===1);
      document.querySelector('#provider-config-tab').click();
      await wait(() => document.querySelector('#provider-name') && document.activeElement.id==='provider-config-tab', 'editing form and tab focus restored');
      check('return to editing restores the selected configuration', document.querySelector('#provider-name').value==='Native_Test' && document.activeElement.id==='provider-config-tab');
      const validateSaved=window.xwxDeck.validateProvider; let draftChecks=0;
      window.xwxDeck.validateProvider=async args=>{draftChecks++;return validateSaved(args);};
      await fill('#provider-url', context.upstream + '/draft');
      document.querySelector('#provider-models-tab').click(); await delay(100);
      await wait(()=>document.querySelector('.provider-model-action button'), 'automatic model directory');
      document.querySelector('.provider-model-action button').click(); await delay(100);
      document.querySelector('#provider-config-tab').click(); await delay(100);
      check('testing a changed draft does not send a request or implicitly save', draftChecks===0 && document.querySelector('#provider-url').value===context.upstream+'/draft');
      window.xwxDeck.validateProvider=validateSaved;
      [...document.querySelectorAll('.configuration-management-actions button')].find(button=>button.textContent==='新增配置').click(); await delay(100);
      check('new catalog uses the shared saved tab instead of a return row', !!document.querySelector('.configuration-grid') && !!document.querySelector('#configuration-saved-tab') && !document.querySelector('.configuration-task-nav'));
      document.querySelector('#configuration-saved-tab').click(); await delay(100);
      check('return from catalog retains original selection and draft', document.querySelector('#provider-url').value===context.upstream+'/draft' && document.querySelector('[data-saved-provider="Native_Test"]').getAttribute('aria-pressed')==='true');
      document.querySelector('.configuration-close').click(); await wait(() => !document.querySelector('[role=dialog]:not([data-position])'), 'edit card closed');
      await wait(() => document.activeElement.id === 'provider-edit-Native_Test', 'closing the manager restores its configuration row');
      check('closing the manager returns focus to its entry', document.activeElement.id === 'provider-edit-Native_Test');
      disclosure.focus(); disclosure.click(); await delay(200);
      check('reopening the shared edit card retains unsaved fields', document.querySelector('#provider-url').value === context.upstream + '/draft' && document.querySelectorAll('#provider-editor').length === 1);
      document.querySelector('.configuration-close').click(); await wait(() => !document.querySelector('[role=dialog]:not([data-position])'), 'draft card closed');

      await dismissToasts();
      document.querySelector('#provider-add').click();
      await wait(() => document.querySelector('[data-service="custom"]'), 'removal fixture service entry');
      document.querySelector('[data-service="custom"]').click();
      await wait(() => document.querySelector('#provider-name'), 'removal fixture form');
      await fill('#provider-name', 'Native_Removal_UI'); await fill('#provider-url', context.upstream); await fill('#provider-key', 'isolated-removal-key');
      document.querySelector('#provider-editor button[type="submit"]').click();
      await wait(() => !document.querySelector('#add-configuration-dialog'), 'removal fixture saved');
      await dismissToasts();
      const removalFixture = (await window.xwxDeck.getProviders()).connections.find(item => item.displayName === 'Native_Removal_UI');
      document.getElementById('provider-edit-' + removalFixture.id).click();
      await wait(() => document.querySelector('#provider-editor .configuration-destructive'), 'native removal action');
      const removeTrigger = document.querySelector('#provider-editor .configuration-destructive');
      check('configuration removal is at the left of the fixed detail footer', removeTrigger.textContent === '移除配置' && removeTrigger.getBoundingClientRect().right < document.querySelector('#provider-editor button[type="submit"]').getBoundingClientRect().left);
      removeTrigger.click(); await wait(() => document.querySelector('[role="alertdialog"]'), 'native removal confirmation');
      [...document.querySelectorAll('[role="alertdialog"] button')].find(button => button.textContent === '取消').click();
      await wait(() => !document.querySelector('[role="alertdialog"]'), 'native removal cancelled');
      check('cancelled native removal preserves the connection', (await window.xwxDeck.getProviders()).connections.some(item => item.id === removalFixture.id));
      removeTrigger.click(); await wait(() => document.querySelector('[role="alertdialog"]'), 'native removal retry');
      [...document.querySelectorAll('[role="alertdialog"] button')].find(button => button.textContent === '移除').click();
      await wait(async () => !(await window.xwxDeck.getProviders()).connections.some(item => item.id === removalFixture.id), 'native removal persisted');
      await wait(() => !document.querySelector('[data-saved-provider="' + removalFixture.id + '"]'), 'native saved list synchronized');
      check('confirmed native removal updates Rust persistence and the saved list', !(await window.xwxDeck.getProviders()).connections.some(item => item.id === removalFixture.id) && !!document.querySelector('[data-saved-provider="Native_Test"]'));
      document.querySelector('.configuration-close').click(); await wait(() => !document.querySelector('#add-configuration-dialog'), 'native removal card closed');
      await dismissToasts();

      const retained = (await window.xwxDeck.getProviders()).connections.find(item=>item.id==='Native_Test');
      await window.xwxDeck.saveProvider({...retained,adapter:'responses'});
      await window.xwxDeck.switchClientProvider({ client: 'codex', providerId: 'Native_Test' });
      await window.xwxDeck.updateCodexConfig({ expectedProviderId: 'Native_Test', compatibleModel: 'pilot-model' });
      await window.xwxDeck.updateCodexEnhancements({ preserveOfficialLogin: true });
      await window.xwxDeck.updateCodexConfig({ expectedProviderId: 'Native_Test', compatibleModel: 'pilot-old' });
      document.querySelector('.rail [data-page="signal"]').click(); await delay(100);
      document.querySelector('.rail [data-page="models"]').click(); await delay(200);
      document.querySelector('[data-client-tab="codex"]').click();
      document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]').click();
      await wait(() => [...document.querySelectorAll('.xwx-choice-positioner:not([hidden]) [role=option]')]
        .some(option => option.textContent.includes('Native_Test') && option.getBoundingClientRect().height > 0), 'preserved-login service option');
      [...document.querySelectorAll('.xwx-choice-positioner:not([hidden]) [role=option]')]
        .find(option => option.textContent.includes('Native_Test') && option.getBoundingClientRect().height > 0).click();
      await wait(() => document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]').textContent.includes('Native_Test'), 'preserved-login service selection');
      await wait(() => document.querySelector('[data-codex-model] button')?.disabled === false, 'preserved-login model picker ready');
      await dismissToasts();
      document.querySelector('[data-codex-model] button').click();await wait(modelMenuReady, 'preserved-login model menu');
      await wait(() => [...document.querySelectorAll('.model-choice-positioner:not([hidden]) [role=option]')].some(option => option.textContent.includes('pilot-model')), 'preserved-login model directory ready');
      check('native model trigger and menu never show the official-login setting as a model badge',
        !document.querySelector('[data-codex-model] button').textContent.includes('保留官方登录')
        && ![...document.querySelectorAll('.model-choice-positioner:not([hidden]) .model-note-badge')].some(badge => badge.textContent === '保留官方登录'));
      [...document.querySelectorAll('.model-choice-positioner:not([hidden]) [role=option]')].find(option => option.textContent.includes('pilot-model')).click();
      const savedModelNotice = () => toastByTitle('模型已保存，开启 Trace 后可用');
      await wait(savedModelNotice, 'preserved-login model prerequisite');
      check('native preserved-login model save explains the current requirement and offers Trace',
        savedModelNotice().querySelector('[data-slot=toast-action]')?.textContent === '开启 Trace'
        && savedModelNotice().querySelector('[data-slot=toast-description]').textContent.startsWith('当前开启了“保留官方登录”')
        && !document.querySelector('#client-panel-codex').textContent.includes('保持官方登录'));
      savedModelNotice().querySelector('[data-slot=toast-action]').click();
      await wait(async () => (await window.xwxDeck.getState()).tracingEnabled, 'model Toast starts actual native Trace');
      await wait(() => ![...document.querySelectorAll('[data-slot=toast-action]')].some(button => button.textContent === '开启 Trace'), 'old prerequisite actions removed');
      check('native model Toast activates Trace and retains the official-login preference',
        (await window.xwxDeck.getCodexEnhancements()).preserveOfficialLogin === true
        && (await window.xwxDeck.getProviders()).selected.codex === 'Native_Test');
      document.querySelector('.rail [data-page="signal"]').click();await delay(200);
      document.querySelector('#captureBtn').click();
      const stoppedModelNotice = () => toastByTitle('ChatGPT 已恢复原配置');
      await wait(stoppedModelNotice, 'native stopped-model guidance');
      check('native Trace off names the restored client, explains model unavailability and offers a working continuation',
        !(await window.xwxDeck.getState()).tracingEnabled
        && stoppedModelNotice().querySelector('[data-slot=toast-action]')?.textContent === '开启 Trace'
        && stoppedModelNotice().textContent.includes('当前第三方模型暂不可用')
        && stoppedModelNotice().textContent.includes('模型选择和登录设置已保留'));
      stoppedModelNotice().querySelector('[data-slot=toast-action]').click();
      await wait(async () => (await window.xwxDeck.getState()).tracingEnabled, 'stopped-model Toast restarts actual native Trace');
      await wait(() => !stoppedModelNotice(), 'stopped-model prerequisite closed after Trace start');
      // The closed toast is aria-hidden before its exit animation removes the
      // action node. Wait for removal, retaining the exact DOM assertion below.
      await wait(() => ![...document.querySelectorAll('[data-slot=toast-action]')].some(button => button.textContent === '开启 Trace'), 'stopped-model action exit animation removed');
      check('native Trace on removes the old start button from the stopped-model Toast',
        ![...document.querySelectorAll('[data-slot=toast-action]')].some(button => button.textContent === '开启 Trace'));
      await window.xwxDeck.updateCodexEnhancements({ preserveOfficialLogin: false });
      document.querySelector('#captureBtn').click();
      await wait(async () => !(await window.xwxDeck.getState()).tracingEnabled, 'restore native direct fixture');
      await dismissToasts();
      document.querySelector('.rail [data-page="signal"]').click(); await delay(300);
      await window.xwxDeck.saveProvider({displayName:'Native_Second',baseUrl:context.upstream,bearerToken:'isolated-test-key',adapter:'responses',codexModel:'pilot-model'});
      document.querySelector('#captureBtn').click();
      await wait(() => document.querySelector('#captureBtn')?.getAttribute('aria-pressed') === 'true', 'native Trace enabled by existing dial');
      check('start Gateway through visible Trace control', (await window.xwxDeck.getState()).backgroundGatewayActive);
      const runningBase=(await window.xwxDeck.getState()).localBaseUrl;
      document.querySelector('.rail [data-page="models"]').click(); await delay(300);
      document.querySelector('[data-client-tab="codex"]').click(); await delay(150);
      const hotSwitchNotices=[];
      const observeHotSwitch=()=>{for(const title of document.querySelectorAll('[data-slot=toast-title]')) {const notice=title.closest('[data-position]');if(notice?.closest('[aria-hidden=true]'))continue;const entry={title:title.textContent,description:notice?.querySelector('[data-slot=toast-description]')?.textContent};if(!hotSwitchNotices.some(previous=>previous.title===entry.title&&previous.description===entry.description))hotSwitchNotices.push(entry);}};
      const hotSwitchObserver=new MutationObserver(observeHotSwitch);hotSwitchObserver.observe(document.body,{childList:true,subtree:true,characterData:true});
      document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]').click(); await delay(100);
      await wait(()=>{const popup=document.querySelector('.xwx-choice-positioner:not([hidden]) .xwx-choice-popup');return popup&&getComputedStyle(popup).opacity==='1'&&!popup.hasAttribute('data-starting-style')&&popup.querySelector('[role=option]')?.getBoundingClientRect().height>0;}, 'hot service picker ready');
      const activeServiceMenu=document.querySelector('.xwx-choice-positioner:not([hidden]) .xwx-choice-popup');
      await wait(()=>[...activeServiceMenu.querySelectorAll('[role=option]')].some(v=>v.textContent.includes('Native_Second')&&v.getBoundingClientRect().height>0), 'visible new service option');
      [...activeServiceMenu.querySelectorAll('[role=option]')].find(v=>v.textContent.includes('Native_Second')).click();
      await wait(()=>hotSwitchNotices.some(notice=>notice.title==='模型服务已切换'), 'hot switch toast');
      await wait(()=>hotSwitchNotices.some(notice=>notice.title==='模型服务已切换'&&notice.description!==undefined), 'hot switch description');
      hotSwitchObserver.disconnect();
      // The real native catalog may outlive the 2 s foreground budget. Both
      // branches must retain the choice and give the precise continuation.
      check('hot switch notice explains client catalog reload or the pending catalog without final punctuation: '+JSON.stringify(hotSwitchNotices), hotSwitchNotices.some(notice=>notice.title==='模型服务已切换'&&['ChatGPT 的模型目录已更新。请等待当前回答结束，完全退出并重新打开客户端，再继续原会话','列表仍在加载，服务配置已保存，可继续操作'].includes(notice.description)));
      check('hot switch success matches the saved provider and model', (await window.xwxDeck.getProviders()).active.codex==='Native_Second' && (await window.xwxDeck.getCodexConfig()).compatible.model==='pilot-model');
      check('ordinary switch shows a toast and retains the listener without a confirmation', !document.querySelector('[role=alertdialog]') && (await window.xwxDeck.getState()).localBaseUrl===runningBase);
      document.querySelector('[data-client-tab="opencode"]').click();
      await wait(()=>document.querySelector('#client-panel-opencode [aria-label="OpenCode 使用的模型服务"]')?.disabled===false,'OpenCode route ready');
      document.querySelector('#client-panel-opencode [aria-label="OpenCode 使用的模型服务"]').click();
      const visibleOption=text=>[...document.querySelectorAll('[role=option]')].find(option=>option.textContent.includes(text)&&option.getBoundingClientRect().height>0);
      const selectOption=option=>{option.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,cancelable:true,pointerType:'mouse',button:0,buttons:1}));option.dispatchEvent(new PointerEvent('pointerup',{bubbles:true,cancelable:true,pointerType:'mouse',button:0,buttons:0}));option.click();};
      await wait(()=>visibleOption('Native_Second'),'OpenCode provider options');
      selectOption(visibleOption('Native_Second'));
      await wait(()=>document.querySelector('#client-panel-opencode [aria-label="OpenCode 使用的模型服务"]')?.textContent.includes('Native_Second'),'OpenCode provider selected');
      await wait(()=>document.querySelector('#client-panel-opencode [aria-label="选择模型"]')?.disabled===false,'OpenCode model picker ready');
      document.querySelector('#client-panel-opencode [aria-label="选择模型"]').click();
      await wait(()=>visibleOption('pilot-model'),'OpenCode model option');
      selectOption(visibleOption('pilot-model'));
      await wait(async()=>{const route=await window.xwxDeck.getClientRoute('opencode');return route.providerId==='Native_Second'&&route.model==='pilot-model';},'OpenCode selection saved by native bridge');
      check('non-Codex native model controls save provider and model to the actual route',true);
      const clientRequest=await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeRequest',args:[{client:'opencode'}]});
      check('client route saved through native model controls forwards a real local request',clientRequest.status===200&&clientRequest.body.includes('[DONE]'));
      document.querySelector('[data-client-tab="codex"]').click();
      document.querySelector('.rail [data-page="signal"]').click(); await delay(200);
      const realReadoutStats = window.xwxDeck.getTraceStats;
      const readoutText = () => document.querySelector('#readoutValue .sr-only')?.textContent;
      const clickPeriod = period => document.querySelector('[data-period="'+period+'"]').click();
      const knownReadout = {total:{tokens:165,costUsd:.003,costComplete:false,knownCostRequests:1},today:{tokens:0,costUsd:0,costComplete:false,knownCostRequests:1},week:{tokens:0,costUsd:0,costComplete:false,knownCostRequests:0},series:[]};
      try {
        window.xwxDeck.getTraceStats = async () => knownReadout;
        // Trace reads statistics on entry, not on every period switch.
        document.querySelector('.rail [data-page="models"]').click(); await delay(200);
        document.querySelector('.rail [data-page="signal"]').click(); await delay(200);
        clickPeriod('total');
        await wait(()=>readoutText()==='165','synthetic known readout reaches actual Trace component');
        document.querySelector('#tokenReadout').click();
        await wait(()=>readoutText()==='$0.003','Trace tiny known amount');
        check('native Trace displays tiny known amounts without stars or partial labels',document.querySelector('#readoutLabel').textContent==='USD'&&!document.querySelector('.readout-partial')&&!/未计价|部分|缺少|可靠|\*/.test(document.querySelector('#tokenReadout').title));
        clickPeriod('today');await wait(()=>readoutText()==='$0.0000','Trace known zero');
        check('native Trace retains known zero despite another request missing usage',document.querySelector('#readoutLabel').textContent==='USD');
        clickPeriod('week');await wait(()=>readoutText()==='—','Trace unknown amount');
        check('native Trace uses a plain dash for unknown amounts without fallback labels',document.querySelector('#readoutLabel').textContent==='USD');
        clickPeriod('total');document.querySelector('#tokenReadout').click();
        await wait(()=>readoutText()==='165','Trace returns to tokens');
        check('native Trace period and amount toggles retain exact known token total',!document.querySelector('.readout-partial'));
      } finally {
        window.xwxDeck.getTraceStats = realReadoutStats;
        clickPeriod('total');
        if(document.querySelector('#readoutLabel').textContent==='USD')document.querySelector('#tokenReadout').click();
      }
      await window.xwxDeck.updateCodexEnhancements({preserveOfficialLogin:false});
      const request = await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeRequest', args: [false] });
      check('native window real streaming round trip', request.status === 200 && request.body.includes('response.completed'));
      const edit=document.createElement('textarea');edit.value='isolated menu selection';edit.style='position:fixed;left:300px;top:200px;z-index:10001';document.body.appendChild(edit);edit.focus();edit.setSelectionRange(0,8);
      const bounds=edit.getBoundingClientRect();
      const menuEvent=new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:Math.min(innerWidth-10,bounds.left+10),clientY:Math.min(innerHeight-10,bounds.top+10)});
      edit.dispatchEvent(menuEvent);
      await wait(()=>document.querySelector('.xwx-edit-menu'),'designed edit menu');
      check('native WebView context menu suppresses system menu and exposes designed edit actions',menuEvent.defaultPrevented && document.querySelector('.xwx-edit-menu').textContent.includes('复制') && document.querySelector('.xwx-edit-menu').textContent.includes('粘贴'));
      const selectAll=[...document.querySelectorAll('.xwx-edit-menu button')].find(button=>button.textContent==='全选');
      const mr=selectAll.getBoundingClientRect();
      check('edit menu remains clickable above the actual native input',document.elementFromPoint(mr.x+mr.width/2,mr.y+mr.height/2)===selectAll);
      selectAll.click();await wait(()=>!document.querySelector('.xwx-edit-menu'),'edit action closes menu');
      check('designed select all changes the actual native input selection',edit.selectionStart===0 && edit.selectionEnd===edit.value.length);
      edit.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:100,clientY:100}));
      document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));
      check('Escape closes edit menu and restores the input focus',!document.querySelector('.xwx-edit-menu') && document.activeElement===edit);
      edit.remove();
      document.querySelector('#dashBtn').click();
      let viewer;for(let i=0;i<400;i++){viewer=await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeViewerReport',args:[]});if(viewer)break;await delay(100);}
      if(viewer?.environmentBlocks?.length&&!viewer.error)environmentBlocks.push(...viewer.environmentBlocks);
      check('native Trace Viewer real render and live SSE',viewer?.passed===true || (!!viewer?.environmentBlocks?.length&&!viewer.error) || (()=>{throw Error(JSON.stringify(viewer));})());
      check('native Trace Viewer actual row interaction',viewer.checks.includes('visible session row opens real request details'));
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeCloseViewer',args:[]});

      const beforeUsageOnly = await window.xwxDeck.getTraceStats();
      const beforeUsageOnlyState = await window.xwxDeck.getState();
      document.querySelector('.rail [data-page="settings"]').click(); await delay(200);
      if (document.querySelector('#trace-settings-content').hidden) document.querySelector('[aria-controls="trace-settings-content"]').click();
      const usageDialog = () => document.querySelector('[role=alertdialog]');
      const usageAction = text => [...usageDialog().querySelectorAll('button')].find(button => button.textContent.trim() === text);
      const assertUsageUnchanged = async label => {
        const state = await window.xwxDeck.getState();
        check(label, state.sessions === beforeUsageOnlyState.sessions && state.traces === beforeUsageOnlyState.traces
          && JSON.stringify((await window.xwxDeck.getTraceStats()).total) === JSON.stringify(beforeUsageOnly.total));
      };
      document.querySelector('#traceUsageOnly').click();
      await wait(()=>document.querySelector('[role=alertdialog]')?.textContent.includes('已有记录默认保留'), 'usage-only explicit choice');
      check('detail cleanup defaults to unchecked', document.querySelector('[role=alertdialog] input[type=checkbox]')?.checked === false);
      [...document.querySelectorAll('[role=alertdialog] button')].find(button=>button.textContent.trim()==='切换').click();
      await wait(async()=> (await window.xwxDeck.getState()).traceUsageOnly, 'usage-only saved while Trace enabled');
      const usageOnlyState = await window.xwxDeck.getState();
      check('usage-only preserves existing details, capacity and running Gateway', usageOnlyState.sessions === beforeUsageOnlyState.sessions && usageOnlyState.traces === beforeUsageOnlyState.traces && usageOnlyState.traceWarningGB === beforeUsageOnlyState.traceWarningGB && usageOnlyState.tracingEnabled && usageOnlyState.localBaseUrl === beforeUsageOnlyState.localBaseUrl);
      check('usage-only preserves exact usage totals in the actual WebView', JSON.stringify((await window.xwxDeck.getTraceStats()).total) === JSON.stringify(beforeUsageOnly.total));
      await wait(()=>document.querySelector('#traceUsageOnly')?.getAttribute('aria-checked')==='true' && document.querySelector('.trace-storage-limit')?.disabled, 'usage-only disables retained detail limit');
      document.querySelector('#traceUsageOnly').click();
      await wait(async()=>!(await window.xwxDeck.getState()).traceUsageOnly && document.querySelector('#traceUsageOnly')?.getAttribute('aria-checked')==='false' && !document.querySelector('#traceUsageOnly').disabled,'detailed capture restored');
      document.querySelector('#traceUsageOnly').click();
      await wait(()=>document.querySelector('[role=alertdialog] input[type=checkbox]'), 'explicit detail cleanup checkbox');
      document.querySelector('[role=alertdialog] input[type=checkbox]').click();
      [...document.querySelectorAll('[role=alertdialog] button')].find(button=>button.textContent.trim()==='切换').click();
      await wait(async()=> (await window.xwxDeck.getState()).traceUsageOnly && (await window.xwxDeck.getState()).traces===0, 'explicit detail cleanup applied');
      check('checked cleanup deletes details and preserves statistics and Gateway', JSON.stringify((await window.xwxDeck.getTraceStats()).total)===JSON.stringify(beforeUsageOnly.total) && (await window.xwxDeck.getState()).localBaseUrl===beforeUsageOnlyState.localBaseUrl);
      await window.xwxDeck.setTraceStoragePolicy({usageOnly:false});
      document.querySelector('.rail [data-page="signal"]').click(); await delay(200);

      await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeCloseWindow', args: [] }); await delay(200);
      const hidden = await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeRequest', args: [true] });
      check('background request after visible close control hides window', hidden.status === 200 && !hidden.visibleDuringRequest);
      await delay(300);
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeRequest',args:[{tool:true}]});
      let toolState=await window.xwxDeck.getState();
      check('completed tool response retains a wait after HTTP activity reaches zero',toolState.activeRequests===0&&toolState.waitingTools===1);
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeRequest',args:[{toolResult:true}]});
      check('an accepted tool result clears the wait in the same WebView process',(await window.xwxDeck.getState()).waitingTools===0);
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeRequest',args:[{tool:true}]});
      document.querySelector('#stopCaptureBtn').click();
      await wait(async()=>!(await window.xwxDeck.getState()).tracingEnabled,'tool wait stopped directly');
      check('tool waiting cannot require a second confirmation or keep Trace running',!document.querySelector('[role=alertdialog]')&&(await window.xwxDeck.getState()).waitingTools===0);
      await wait(()=>!document.querySelector('.idle-state').inert&&!document.body.dataset.traceSwitching,'restart control ready');
      document.querySelector('#captureBtn').click();await wait(async()=>(await window.xwxDeck.getState()).tracingEnabled,'Trace restarted');
      const held=window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeRequest',args:[{hold:true}]});
      await wait(async()=>(await window.xwxDeck.getState()).activeRequests===1,'held native request active');
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeTrayAction',args:[false]});
      const interrupted=await held;
      await wait(async()=>!(await window.xwxDeck.getState()).tracingEnabled,'tray directly stops active request');
      check('native tray interrupts once without confirmation or replay',!document.querySelector('[role=alertdialog]')&&interrupted.status===200&&interrupted.body.includes('native')&&!interrupted.body.includes('response.completed'));
      await wait(()=>!document.querySelector('.idle-state').inert&&!document.body.dataset.traceSwitching,'stop transition complete');
      document.querySelector('#captureBtn').click();await wait(async()=>(await window.xwxDeck.getState()).tracingEnabled,'restart for conflict');
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeExternalClientConflict',args:[]});
      document.querySelector('#stopCaptureBtn').click();
      await wait(async()=>!(await window.xwxDeck.getState()).tracingEnabled,'conflicting route stops directly');
      check('an owned external conflict is overwritten without repair or takeover dialogs',!document.querySelector('[role=alertdialog]')&&!(await window.xwxDeck.getState()).backgroundGatewayActive);
      await wait(()=>!document.querySelector('.idle-state').inert&&!document.body.dataset.traceSwitching,'recovery transition complete');
      document.querySelector('#captureBtn').click();await wait(async()=>(await window.xwxDeck.getState()).tracingEnabled,'restart after conflict');
      const afterRepairRequest=await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeRequest',args:[false]});
      check('the same Deck process completes a real request after conflict recovery',afterRepairRequest.status===200&&afterRepairRequest.body.includes('response.completed'));
      document.querySelector('#stopCaptureBtn').click();await wait(async()=>!(await window.xwxDeck.getState()).tracingEnabled,'repeated stop after recovery');
      check('a repeated stop closes the Gateway without a second confirmation',!document.querySelector('[role=alertdialog]')&&!(await window.xwxDeck.getState()).backgroundGatewayActive);

      await wait(()=>!document.body.dataset.traceSwitching,'stop feedback complete before next tray operation');
      await dismissToasts();
      await window.__TAURI__.core.invoke('pilot_rpc', {method:'smokeTrayAction',args:[true]});
      await wait(()=>document.querySelector('#stopCaptureBtn') && !document.querySelector('#stopCaptureBtn').disabled,'tray starts through shared controller');
      await wait(()=>!!toastByTitle('Trace 已开启')&&!document.body.dataset.traceSwitching,'tray start feedback complete');
      await dismissToasts();
      document.querySelector('.rail [data-page="models"]').click();
      await window.__TAURI__.core.invoke('pilot_rpc', {method:'smokeTrayAction',args:[false]});
      const stopResults=()=>toastTitles().filter(t=>/已恢复原配置|^Trace 已关闭$/.test(t.textContent));
      await wait(()=>stopResults().length>0 && !toastByTitle('正在恢复直连…'),'tray stop combined result');
      check('tray stop from another page keeps one result and restores direct files', stopResults().length===1 && !(await window.xwxDeck.getState()).backgroundGatewayActive && (await window.xwxDeck.getCodexConfig()).activeBaseUrl===context.upstream);
      await window.__TAURI__.core.invoke('pilot_rpc', {method:'smokeTrayAction',args:[false]});
      await wait(()=>!toastByTitle('正在恢复直连…'),'stale tray stop completes');
      check('stale native Stop action cannot reverse into Start', !(await window.xwxDeck.getState()).tracingEnabled);

      await dismissToasts();
      document.querySelector('[data-client-tab="codex"]').click();
      await publishNotice({message:'隔离菜单重叠验证',description:'保持这条恢复提示可见，再选择模型。'.repeat(35),type:'error',persistent:true,action:'repair'});
      await wait(()=>!!toastByTitle('隔离菜单重叠验证'),'overlap fixture visible');
      document.querySelector('[data-codex-model] button').click();
      await wait(modelMenuReady,'model popup positioned below global Toast');
      await wait(()=>toastByTitle('隔离菜单重叠验证').getBoundingClientRect().height>0,'overlap Toast measured');
      const option=document.querySelector('.model-choice-positioner .xwx-choice-popup [role=option]'),optionBox=option.getBoundingClientRect(),noticeBox=toastByTitle('隔离菜单重叠验证').getBoundingClientRect();
      const left=Math.max(optionBox.left,noticeBox.left),right=Math.min(optionBox.right,noticeBox.right),top=Math.max(optionBox.top,noticeBox.top),bottom=Math.min(optionBox.bottom,noticeBox.bottom);
      const x=(left+right)/2,y=(top+bottom)/2,hit=document.elementFromPoint(x,y);
      const menu=option.closest('.model-choice-positioner'),viewport=toastByTitle('隔离菜单重叠验证').closest('[data-slot=toast-viewport]');
      layerEvidence.push({menuClass:menu.className,menuZ:getComputedStyle(menu).zIndex,toastZ:getComputedStyle(viewport).zIndex,optionBox:optionBox.toJSON(),toastBox:noticeBox.toJSON(),point:{x,y},hit:hit?{tag:hit.tagName,className:hit.className,role:hit.getAttribute('role')}:null,positioners:[...document.querySelectorAll('.xwx-choice-positioner')].map(node=>({className:node.className,hidden:node.hidden,zIndex:getComputedStyle(node).zIndex}))});
      check('global Toast is above the model menu',Number(getComputedStyle(viewport).zIndex)>Number(getComputedStyle(menu).zIndex));
      check('overlapping notification receives the pointer hit',left<right&&top<bottom&&toastByTitle('隔离菜单重叠验证').contains(hit));
      const notification=toastByTitle('隔离菜单重叠验证');
      const close=notification.querySelector('[data-slot="toast-close"]'),closeBox=close.getBoundingClientRect();
      check('topmost notification close control remains reachable',close.contains(document.elementFromPoint(closeBox.left+closeBox.width/2,closeBox.top+closeBox.height/2)));
      close.click();
      await wait(()=>!toastByTitle('隔离菜单重叠验证'),'topmost recovery notice dismissed');
      document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
      await wait(()=>!document.querySelector('.model-choice-positioner:not([hidden])'),'menu closed after notification');
      document.querySelector('[data-codex-model] button').click();
      await wait(modelMenuReady,'model menu reopened after feedback');
      const nextOption=[...document.querySelectorAll('.model-choice-positioner .xwx-choice-popup [role=option]')].find(node=>node.querySelector('.model-option-id'));
      const expectedModel=nextOption.querySelector('.model-option-id').textContent;
      const nextBox=nextOption.getBoundingClientRect(),nx=nextBox.left+nextBox.width/2,ny=nextBox.top+nextBox.height/2;
      nextOption.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true,cancelable:true,pointerType:'mouse',button:0,buttons:1,clientX:nx,clientY:ny}));
      nextOption.dispatchEvent(new PointerEvent('pointerup',{bubbles:true,cancelable:true,pointerType:'mouse',button:0,buttons:0,clientX:nx,clientY:ny}));
      nextOption.dispatchEvent(new MouseEvent('click',{bubbles:true,cancelable:true,detail:1,button:0,clientX:nx,clientY:ny}));
      await wait(()=>!document.querySelector('.model-choice-positioner:not([hidden])'),'model selected after notification dismissal');
      await wait(async()=> (await window.xwxDeck.getCodexConfig()).compatible.model===expectedModel,'selected model persisted after notification');
      check('model selection still works after notification dismissal',(await window.xwxDeck.getCodexConfig()).compatible.model===expectedModel);
      await dismissToasts();

    }
    document.querySelector('.rail [data-page="signal"]').click(); await delay(300);
    document.querySelector('.rail [data-page="settings"]').click(); await delay(150);
    check('language uses a quiet current value without a switch or search', document.querySelector('#applicationLanguage').getAttribute('role') !== 'switch' && document.querySelector('#applicationLanguage').textContent === '简体中文' && !document.querySelector('#applicationLanguage input'));
    const chooseLanguage = async (name, locale) => {
      document.querySelector('#applicationLanguage').click();
      await wait(() => document.querySelectorAll('.language-menu [role=option]').length === 9, 'nine language choices');
      check('language menu has native names and no search field', !document.querySelector('.language-menu input'));
      [...document.querySelectorAll('.language-menu [role=option]')].find(option => option.textContent.trim() === name).click();
      // Let React commit the busy state before checking that persistence finished.
      await delay(100);
      await wait(() => document.documentElement.lang === locale && document.querySelector('#applicationLanguage').getAttribute('aria-busy') === 'false' && !document.querySelector('#applicationLanguage').disabled, `saved language ${locale}`);
      check(`native language ${locale} saved`, (await window.xwxDeck.getState()).language === locale);
    };
    const languageClientTab = document.querySelector('[data-client-tab][aria-selected="true"]');
    for (const [name, locale] of [['繁體中文','zh-TW'],['日本語','ja'],['한국어','ko'],['Français','fr'],['Deutsch','de'],['Español','es'],['Português (Brasil)','pt-BR'],['English','en']]) await chooseLanguage(name, locale);
    await wait(() => document.documentElement.lang === 'en' && document.querySelector('#page-settings').textContent.includes('Application'), 'English rendered');
    check('English switch is saved in native preferences', (await window.xwxDeck.getState()).language === 'en');
    check('language switching preserves theme, client tabs and named services', document.documentElement.dataset.theme === 'day' && (await window.xwxDeck.getModelClients()).includes('opencode') && (await window.xwxDeck.getProviders()).connections.some(item => item.displayName === 'Native_Second'));
    document.querySelector('.rail [data-page="models"]').click(); await delay(150);
    check('model page and shared controls update without remounting the selected client', document.querySelector('#page-models h1').textContent === 'Models' && document.querySelector('.models-manage-clients')?.getAttribute('aria-label') === 'Add client' && document.querySelector('.models-my-configurations')?.textContent.includes('My configurations') && document.querySelector('[data-client-tab][aria-selected="true"]') === languageClientTab);
    document.querySelector('.rail [data-page="settings"]').click(); await delay(150);
    await chooseLanguage('简体中文', 'zh-CN');
    await wait(() => document.documentElement.lang === 'zh-CN' && document.querySelector('#page-settings').textContent.includes('应用'), 'Chinese restored');
    check('Chinese switch is saved in native preferences', (await window.xwxDeck.getState()).language === 'zh-CN');
    document.querySelector('.rail [data-page="signal"]').click(); await delay(150);
    check('repair entry has no redundant Support heading', !document.querySelector('.repair-entry-group .group-label'));
    for(const section of ['model-config-content','trace-settings-content','application-settings-content']){const button=document.querySelector(`[aria-controls="${section}"]`);if(document.getElementById(section).hidden)button.click();}
    document.querySelector('.rail [data-page="settings"]').click(); await delay(100);
    document.querySelector('#automaticUpdatesToggle').click();await wait(()=>!document.querySelector('#automaticUpdatesToggle').disabled, 'update preference saved');
    document.querySelector('#currentVersion').click();
    await wait(()=>{
      if (document.body.textContent.includes('XwX Deck 9.9.9 可更新') && document.body.textContent.includes('立即下载')) return true;
      return false;
    }, 'update notification while automatic updates disabled');
    check('new release notification includes manual download with automatic updates disabled', (await window.xwxDeck.getState()).automaticUpdates===false);
    const updateSidebarCollapsed = document.body.dataset.sidebar === 'collapsed';
    if (updateSidebarCollapsed) document.querySelector('#railToggle').click();
    await wait(() => document.body.dataset.sidebar !== 'collapsed', 'expanded update cue');
    const updateCue = document.querySelector('#settingsUpdateCue');
    const settingsGear = updateCue.parentElement.querySelector(':scope > svg');
    const expandedGear = settingsGear.getBoundingClientRect();
    check('expanded sidebar retains its download icon', getComputedStyle(updateCue.querySelector('svg')).display !== 'none' && getComputedStyle(updateCue).backgroundColor === 'rgba(0, 0, 0, 0)');
    document.querySelector('#railToggle').click();
    await wait(() => document.body.dataset.sidebar === 'collapsed', 'collapsed update cue');
    const dot = updateCue.getBoundingClientRect(), gear = settingsGear.getBoundingClientRect(), dotStyle = getComputedStyle(updateCue);
    updateCueEvidence = { dot: dot.toJSON(), gear: gear.toJSON(), background: dotStyle.backgroundColor, color: dotStyle.color, radius: dotStyle.borderRadius, hiddenChildren: [...updateCue.children].map(child => getComputedStyle(child).display) };
    check('collapsed sidebar renders a 6px solid green update dot', dot.width === 6 && dot.height === 6 && dotStyle.borderRadius === '50%' && dotStyle.backgroundColor === dotStyle.color && dotStyle.backgroundColor !== 'rgba(0, 0, 0, 0)');
    check('collapsed update dot hides the download glyph and clears the gear', [...updateCue.children].every(child => getComputedStyle(child).display === 'none') && (dot.left > gear.right || dot.bottom < gear.top));
    check('collapsed update dot retains the version status tooltip', updateCue.parentElement.getAttribute('data-tip').includes('9.9.9'));
    document.querySelector('#railToggle').click();
    await wait(() => document.body.dataset.sidebar !== 'collapsed', 'restored expanded update cue');
    const restoredGear = settingsGear.getBoundingClientRect();
    check('expanding restores the download glyph without changing gear geometry', getComputedStyle(updateCue.querySelector('svg')).display !== 'none' && restoredGear.x === expandedGear.x && restoredGear.y === expandedGear.y && restoredGear.width === expandedGear.width && restoredGear.height === expandedGear.height);
    if (updateSidebarCollapsed) document.querySelector('#railToggle').click();
    document.querySelector('#automaticUpdatesToggle').click();await wait(()=>!document.querySelector('#automaticUpdatesToggle').disabled, 'update preference restored');
    document.querySelector('.rail [data-page="signal"]').click();await delay(100);
    if(context.nativeOfficial){
      await window.xwxDeck.switchClientProvider({client:'claude',providerId:null});
      const nativeConfig=await window.xwxDeck.getCodexConfig();
      const preview=await window.xwxDeck.previewConfigurationImport({sources:[{source:'auto',path:nativeConfig.authPath}]});
      const item=preview.sources.flatMap(source=>source.items).find(item=>item.accountKind==='official'&&item.status==='new');
      check('native official fixture is offered only through explicit import',!!item);
      const imported=await window.xwxDeck.importConfigurations({sources:preview.sources.map(({source,path})=>({source,path})),targetDigest:preview.targetDigest,fingerprints:[item.fingerprint]});
      const accountId=(await window.xwxDeck.getSubscriptionAccounts()).accounts.find(account=>account.importedLogin&&account.email==='native-official@example.test').id;
      await window.xwxDeck.connectSubscriptionAccount(accountId);
      const provider=(await window.xwxDeck.getProviders()).connections.find(row=>row.subscriptionAccountId===accountId);
      check('Rust verifies the imported official identity matches the native client login',provider.codexNativeOfficial===true);
      await window.xwxDeck.updateProviderClientModel({providerId:provider.id,client:'codex',model:'gpt-6.1-sol'});
      window.dispatchEvent(new Event('xwxdeck:metadata-changed'));
      document.querySelector('.rail [data-page="models"]').click();await delay(250);
      document.querySelector('[data-client-tab="codex"]').click();await dismissToasts();
      document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]').click();
      await wait(()=>[...document.querySelectorAll('[role=option]')].some(option=>option.textContent==='ChatGPT 官方登录'),'native official service option');
      [...document.querySelectorAll('[role=option]')].find(option=>option.textContent==='ChatGPT 官方登录').click();
      await wait(async()=>(await window.xwxDeck.getProviders()).active.codex===provider.id&&document.querySelector('[data-codex-model]')?.dataset.value==='gpt-6.1-sol'&&!document.querySelector('[data-codex-model] button')?.disabled,'native official service committed');
      check('native official service switch shows no request to enable Trace',![...document.querySelectorAll('[data-position]:not([aria-hidden=true])')].some(notice=>notice.textContent.includes('需要开启 Trace')));
      await dismissToasts();document.querySelector('[data-codex-model] button').click();
      await wait(()=>[...document.querySelectorAll('.model-choice-positioner [role=option]')].some(option=>option.textContent.includes('gpt-6-luna')),'native official model list');
      check('native official models have no needs-Trace badge',![...document.querySelectorAll('.model-choice-positioner .model-note-badge')].some(badge=>badge.textContent==='需 Trace'));
      [...document.querySelectorAll('.model-choice-positioner [role=option]')].find(option=>option.textContent.includes('gpt-6-luna')).click();
      await wait(async()=>(await window.xwxDeck.getCodexConfig()).compatible.model==='gpt-6-luna'&&!document.querySelector('[data-codex-model] button')?.disabled,'native official model saved');
      await wait(()=>[...document.querySelectorAll('[data-position]:not([aria-hidden=true])')].some(notice=>notice.textContent.includes('模型选择已保存')),'native official plain saved toast');
      const nativeState=await window.xwxDeck.getState(),savedNative=await window.xwxDeck.getCodexConfig();
      check('official model save uses a plain application Toast without requiring Trace',![...document.querySelectorAll('[data-position]:not([aria-hidden=true])')].some(notice=>notice.textContent.includes('需要开启 Trace')||notice.textContent.includes('协议由 XwX Deck')));
      check('native official selection stays direct with Trace and Gateway off',!nativeState.tracingEnabled&&!nativeState.backgroundGatewayActive&&!nativeState.connectionNotice&&savedNative.officialModel==='gpt-6-luna'&&!savedNative.warning&&await window.xwxDeck.disableBreaksCodex()===false);
    }
    await dismissToasts();
    document.querySelector('.rail [data-page="settings"]').click();
    await wait(() => document.querySelector('#backupEntry'), 'backup settings entry');
    document.querySelector('#backupEntry').scrollIntoView({ block: 'nearest' });
    await delay(120);
    const entryBefore = document.querySelector('#backupEntry').getBoundingClientRect();
    document.querySelector('#backupEntry').click();
    await wait(() => document.querySelector('#backupsSheet') && !document.querySelector('.backup-history-loading'), 'native backup history');
    const backupRows = await window.xwxDeck.getBackupHistory();
    check('backup history uses the real native records', document.querySelectorAll('#backupsSheet .backup-record').length === backupRows.length);
    check('backup history omits file paths and status columns', ![...document.querySelectorAll('.backup-record-name')].some(row => /settings-.*json|config-backup-.*toml|待处理/.test(row.textContent)));
    const backupName = document.querySelector('.backup-record-name');
    const restoreButton = document.querySelector('.backup-record-actions .btn:not(:has(svg))');
    if (backupName && restoreButton) check('backup name and restore use a shared line height', getComputedStyle(backupName).lineHeight === getComputedStyle(restoreButton).lineHeight);
    const backupPanel = document.querySelector('#backupsSheet');
    const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;
    // Reduced motion keeps a brief opacity fade but drops the slide.
    check('backup sheet shares the side panel slide and respects reduced motion', reducedMotion
      ? getComputedStyle(backupPanel).transitionProperty === 'opacity'
      : getComputedStyle(backupPanel).transitionProperty === 'transform');
    document.querySelector('#backupsSheet button[aria-label="关闭备份"]').click();
    await wait(() => !document.querySelector('#backupsSheet'), 'backup sheet closed');
    await delay(120);
    const entryAfter = document.querySelector('#backupEntry').getBoundingClientRect();
    check('backup entry keeps its grid position after interaction '+JSON.stringify({ before: entryBefore.toJSON(), after: entryAfter.toJSON() }), Math.abs(entryBefore.x-entryAfter.x)<.5 && Math.abs(entryBefore.y-entryAfter.y)<.5);
    check('ordinary buttons do not animate scale or position', !getComputedStyle(document.querySelector('#backupEntry')).transitionProperty.includes('transform'));
    check('no framework overlay', !document.querySelector('vite-error-overlay, nextjs-portal'));
    if (window.__pilotErrors.length) throw Error('console health: ' + JSON.stringify(consoleErrors));
    check('console health', true);
    if (context.physical) {
      await dismissToasts();
      document.querySelector('.rail [data-page="models"]').click();
      document.querySelector('[data-client-tab="codex"]').click();
      await publishNotice({message:'隔离物理输入验收',description:'这条恢复提醒与模型菜单重叠。请用鼠标和键盘选择模型，提醒应继续可操作。'.repeat(25),type:'error',persistent:true,action:'repair'});
      await wait(()=>!!toastByTitle('隔离物理输入验收'),'physical fixture ready');
      document.querySelector('[data-codex-model] button').click();
      await wait(modelMenuReady,'physical model menu positioned');
    }
    const report = { passed: environmentBlocks.length===0, environmentBlocks, checks, layerEvidence, keyMetrics, updateCueEvidence, hotSwitchNotices, title: document.title, url: location.href, viewport: { width: innerWidth, height: innerHeight }, runtime: document.body.dataset.runtime, errors: window.__pilotErrors, userAgent: navigator.userAgent };
    await window.__TAURI__.core.invoke('pilot_smoke_report', { report });
  } catch (error) {
    await window.__TAURI__.core.invoke('pilot_smoke_report', { report: { passed: false, checks, layerEvidence, keyMetrics, hotSwitchNotices, error: String(error), modelUi: { notices:[...document.querySelectorAll('[data-position]:not([aria-hidden=true])')].map(notice=>({title:notice.querySelector('[data-slot=toast-title]')?.textContent,description:notice.querySelector('[data-slot=toast-description]')?.textContent})), selectedService:document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]')?.textContent, nativeProviders:await window.xwxDeck.getProviders().then(value=>({selected:value.selected,active:value.active,warning:value.warning})).catch(String), nativeModel:await window.xwxDeck.getCodexConfig().then(value=>({mode:value.mode,model:value.compatible?.model,warning:value.warning,activeBaseUrl:value.activeBaseUrl})).catch(String), nativeTrace:await window.xwxDeck.getState().then(value=>({tracingEnabled:value.tracingEnabled,backgroundGatewayActive:value.backgroundGatewayActive,localBaseUrl:value.localBaseUrl,lastError:value.lastError})).catch(String), selection:document.querySelector('[data-codex-model]')?.dataset.value, trigger:[...document.querySelectorAll('[data-codex-model] button')].map(button=>({text:button.textContent,disabled:button.disabled,expanded:button.getAttribute('aria-expanded'),rect:button.getBoundingClientRect().toJSON()})), menus:[...document.querySelectorAll('.model-choice-positioner')].map(menu=>({hidden:menu.hidden,opacity:getComputedStyle(menu).opacity,rect:menu.getBoundingClientRect().toJSON(),items:[...menu.querySelectorAll('[role=option]')].map(item=>item.textContent)})) }, errors: window.__pilotErrors } });
  }
})();
