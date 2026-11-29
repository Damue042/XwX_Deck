(async () => {
  const checks = [];
  const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
  const wait = async (test, label, attempts = 100) => {
    void window.__TAURI__.core.invoke('pilot_smoke_progress', { checks: [...checks], pending: label }).catch(() => {});
    for (let i = 0; i < attempts; i++) { if (await test()) return; await delay(100); }
    throw new Error(`Timed out: ${label}; viewport=${innerWidth}x${innerHeight}; page=${document.querySelector('.page.current')?.id}; clients=${JSON.stringify([...document.querySelectorAll('[data-client-tab]')].map(tab=>({id:tab.dataset.clientTab,selected:tab.getAttribute('aria-selected')})))}; dialogs=${JSON.stringify([...document.querySelectorAll('[role=dialog]:not([data-position])')].map(dialog=>dialog.id))}`);
  };
  const check = (label, value) => { if (!value) throw new Error(label); checks.push(label); void window.__TAURI__.core.invoke('pilot_smoke_progress', {checks: [...checks]}).catch(() => {}); };
  const layerEvidence = [], hotSwitchNotices = [], environmentBlocks = [];
  let keyMetrics;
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
        const basicLayout = { key: document.querySelector('#provider-key').getBoundingClientRect().toJSON(), fields: fields.getBoundingClientRect().toJSON(), viewport: { width: innerWidth, height: innerHeight }, rows: fields.querySelectorAll('.field-row').length };
        check(`${label} all three basic fields fit the default window without a clipped Key: ${JSON.stringify(basicLayout)}`,basicLayout.key.bottom<=basicLayout.fields.bottom);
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
    // Give an authorized native UI controller time to raise this exact test
    // window. The focus assertion still must hold; other waits remain unchanged.
    await wait(() => document.hasFocus(), 'native foreground window before keyboard-focus acceptance', 600);
    for (const [family, sample] of [['Urbanist', 'Windows model'], ['Noto Sans SC', '模型请求']]) {
      const loaded = await document.fonts.load(`400 14px "${family}"`, sample);
      check(`native manager loads bundled ${family} glyphs offline`, loaded.length > 0 && loaded.every(face => face.status === 'loaded'));
    }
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
        check(`onboarding step ${step} focuses inside its modal at ${width}x${height}; active=${document.activeElement?.tagName}#${document.activeElement?.id}; documentFocus=${document.hasFocus()}; visibleHeading=${setup.querySelector('.onboarding-step:not([hidden]) h1')?.getBoundingClientRect().height}`,setup.contains(document.activeElement));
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
    check('manageable clients default selected while unsupported clients stay disabled without writes', (await window.xwxDeck.getModelClients()).length===0 && [...document.querySelectorAll('[data-detected-client]')].every(client=>discovery.clients.some(item=>item.installed&&item.modelManagement!==false&&canonicalClient(item.id)===client.dataset.detectedClient) ? client.getAttribute('aria-pressed')==='true' : client.disabled&&client.getAttribute('aria-pressed')==='false') && getComputedStyle(document.querySelector('[data-detected-client="codex"] .provider-brand-icon')).filter==='none' && getComputedStyle(document.querySelector('[data-detected-client="codex"]')).backgroundColor==='rgba(0, 0, 0, 0)');
    document.querySelector('[data-detected-client="codex"]').click(); await delay(50);
    check('explicit deselection mutes the client without writing settings', document.querySelector('[data-detected-client="codex"]').getAttribute('aria-pressed')==='false' && getComputedStyle(document.querySelector('[data-detected-client="codex"] .provider-brand-icon')).filter==='grayscale(1)' && (await window.xwxDeck.getModelClients()).length===0);
    document.querySelector('.configuration-import-refresh').click();
    // Let this refresh commit its busy state before checking completion.
    // An old enabled DOM snapshot can otherwise pass before React commits.
    await delay(0);
    const importBack = () => document.querySelector('#onboarding-setup .onboarding-foot > .btn');
    const importBackReady = () => importBack()?.disabled === false && importBack().getAttribute('aria-disabled') !== 'true';
    await wait(()=>!document.querySelector('.configuration-import-refresh').disabled&&importContinue()&&importBackReady(),'combined client and configuration refresh');
    check('import recheck retains detected clients and configuration preview',JSON.stringify(detectedClients())===JSON.stringify(expectedClients)&&!!document.querySelector('.configuration-import-list'));
    check('rechecking preserves explicit client deselection',document.querySelector('[data-detected-client="codex"]').getAttribute('aria-pressed')==='false');
    check('client detection and import preview do not change services or activate a route',JSON.stringify(await window.xwxDeck.getProviders())===onboardingProviders);
    await wait(importBackReady,'refreshed import return button is enabled');
    importBack().click();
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
    check('nonblank production renderer', document.querySelector('.rail [data-page="signal"]')?.getBoundingClientRect().height > 0 && document.querySelector('#page-models h1')?.getBoundingClientRect().height > 0);
    for(const section of ['models','trace','application'])localStorage.removeItem(`xwx-deck:settings:${section}:expanded:v1`);
    const fresh = await window.xwxDeck.getProviders();
    check('empty new-install connections', fresh.connections.length === 0);
    for (const page of ['models', 'settings', 'signal']) {
      document.querySelector(`.rail [data-page="${page}"]`).click();
      await delay(400);
      check(`navigate ${page}`, document.querySelector(`.rail [data-page="${page}"]`).getAttribute('aria-current') === 'page');
    }
    check('configuration synchronization page removed', !document.querySelector('.rail [data-page=sync]') && !document.querySelector('#page-sync'));
    check('tools page removed', !document.querySelector('.rail [data-page="tools"]') && !document.querySelector('#page-tools'));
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
    check('client existing route is preserved without a redundant login service option', document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]').textContent === '选择模型服务');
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
    document.querySelector('.rail-btn[data-page="signal"]').click();
    await wait(() => document.querySelector('#page-signal.current'),'Trace appearance page');
    document.querySelector('#appearanceTriggerIdle').click();
    await wait(() => document.querySelector('#appearanceDrawer.open'),'appearance drawer');
    const dark = document.querySelector('#themeToggle');
    check('existing theme control', dark);
    dark.click(); await delay(600);
    check('theme via visible control', document.documentElement.dataset.theme === 'night');
    const runtime = await window.xwxDeck.getState();
    check('native theme authoritative', runtime.theme === 'night');
    document.querySelector('.appearance-close').click();
    document.querySelector('.rail-btn[data-page="settings"]').click();
    await wait(() => document.querySelector('#page-settings.current'),'settings after theme');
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
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(document.querySelector('#traceWarningGB'), '2');
    document.querySelector('#traceWarningGB').dispatchEvent(new Event('input', { bubbles: true })); await delay(100);
    document.querySelector('#traceWarningGB').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    for (let i=0;i<50 && (await window.xwxDeck.getState()).traceWarningGB !== 2;i++) await delay(100);
    check('capacity saves on Enter without clearing automatic cleanup', (await window.xwxDeck.getState()).traceWarningGB === 2 && (await window.xwxDeck.getState()).traceAutoCleanup);
    await window.xwxDeck.setTraceStoragePolicy({ limitGB: 1 });

    document.querySelector('.rail-btn[data-page="signal"]').click();
    await wait(() => document.querySelector('#page-signal.current'),'appearance restore');
    document.querySelector('#appearanceTriggerIdle').click();
    await wait(() => document.querySelector('#appearanceDrawer.open'),'appearance drawer restore');
    document.querySelector('#themeToggle').click(); await delay(600);
    document.querySelector('.appearance-close').click();
    document.querySelector('.rail-btn[data-page="settings"]').click();
    await wait(() => document.querySelector('#page-settings.current'),'settings after theme restore');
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
    await wait(() => !document.querySelector('#repairCenterSheet[data-starting-style]'), 'repair panel animation settled');
    const repairButtons = [...document.querySelectorAll('.repair-action-button, .repair-reset-button')];
    check('repair action buttons share a consistent compact size and short labels', repairButtons.every(button => Math.abs(button.getBoundingClientRect().width - 72) < .5 && Math.abs(button.getBoundingClientRect().height - 32) < .5 && ['检查', '恢复', '重置'].includes(button.textContent.trim())) || (() => { throw Error(JSON.stringify(repairButtons.map(button => ({ text: button.textContent, width: button.getBoundingClientRect().width, height: button.getBoundingClientRect().height })))); })());
    document.querySelector('#inspectTraceIndex').click();
    await wait(() => document.querySelector('#repairCenterSheet').textContent.includes('暂无记录。'), 'empty Trace inspection');
    check('manual index inspection lives in Repair and healthy data never offers a repair', !document.querySelector('#applyTraceIndexRepair'));
    document.querySelector('#repairCenterClose').click(); await delay(200);

    document.querySelector('#repairCenterTrigger').click(); await delay(200);
    check('repair center uses spacing without header, section or panel dividers', getComputedStyle(document.querySelector('.repair-sheet-header')).borderBottomWidth === '0px' && getComputedStyle(document.querySelector('.repair-sheet-popup')).borderLeftWidth === '0px' && [...document.querySelectorAll('.repair-action-section, .repair-notices, .repair-notice')].every(element => getComputedStyle(element).borderTopWidth === '0px' && getComputedStyle(element).borderBottomWidth === '0px'));
    document.querySelector('#repairCenterClose').click(); await delay(200);
    check('navigation has no horizontal or vertical dividers', !document.querySelector('.rail-sep') && getComputedStyle(document.querySelector('.rail')).borderRightWidth === '0px');
    const context = await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeContext', args: [] });
    if (context.upstream) {
      check('configuration entry shares the model configuration row while folded', document.querySelector('#provider-add').parentElement === document.querySelector('[aria-controls="model-config-content"]').parentElement && document.querySelector('#model-config-content').hidden && document.querySelector('#provider-add').getBoundingClientRect().height > 0 && !document.querySelector('.model-config-subheading') && !document.querySelector('.configuration-page-head'));
      document.querySelector('#provider-add').click(); await delay(200);
      check('configuration categories have no search controls or tab divider', !document.querySelector('.configuration-dialog input[type=search]') && getComputedStyle(document.querySelector('.configuration-tabs')).borderBottomWidth === '0px');
      check('four configuration categories use one tab row', document.querySelectorAll('.configuration-header .configuration-tabs [role=tab]').length===4 && document.querySelector('#configuration-services-tab').textContent==='API 服务');
      check('one configuration dialog with services selected by default', document.querySelectorAll('[role="dialog"]:not([data-position])').length === 1 && document.querySelector('#configuration-services-tab').getAttribute('aria-selected') === 'true');
      check('initial service grid contains icon and name for every preset', document.querySelectorAll('.configuration-grid [data-service]').length === 31 && [...document.querySelectorAll('.configuration-grid [data-service]')].every(button => button.querySelector('.provider-brand-icon')));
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
        check('import file and icon actions share an aligned three-column toolbar '+width,file.left<help.left&&help.left<refresh.left&&Math.abs((file.top+file.height/2)-(refresh.top+refresh.height/2))<2);
      }
      await window.__TAURI__.core.invoke('pilot_rpc',{method:'smokeResizeWindow',args:[{width:1040,height:560}]});
      importFixture.sources[0].items=shortImportItems;
      document.querySelector('.configuration-import-refresh').click();
      await wait(()=>document.querySelectorAll('.configuration-import-item').length===2&&!document.querySelector('.configuration-import-refresh').disabled,'restore short import');
      const cancelImport = document.querySelector('.configuration-import-actions .btn:not(.primary)'), primaryImport = document.querySelector('.configuration-import-actions .primary');
      check('detected configurations start unchecked and require explicit selection', !document.querySelector('.configuration-import input[type=checkbox]').checked && primaryImport.disabled);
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
      document.querySelector('.configuration-import-actions .btn:not(.primary)').click();
      await wait(() => document.querySelector('.configuration-header .configuration-tabs') && document.activeElement===document.querySelector('.configuration-import-entry'), 'import Cancel restores the directory and focus');
      check('Cancel restores the configuration directory and keyboard focus without writing', !!document.querySelector('.configuration-header .configuration-tabs') && document.activeElement===document.querySelector('.configuration-import-entry') && importRequests.length===0 && (await window.xwxDeck.getProviders()).connections.length===0);
      document.querySelector('.configuration-import-entry').click();
      await wait(() => document.querySelector('.configuration-import input[type=checkbox]') && !document.querySelector('.configuration-import-refresh').disabled,'reopened import');
      check('reopened import defaults detected clients on while leaving configurations unchecked',[...document.querySelectorAll('[data-detected-client]')].some(button=>button.getAttribute('aria-pressed')==='true') && !document.querySelector('.configuration-import input[type=checkbox]').checked);
      for (const button of document.querySelectorAll('[data-detected-client]')) if (button.getAttribute('aria-pressed')==='true') button.click();
      await delay(50);
      check('reopened import keeps every configuration unchecked', document.querySelector('.configuration-import-actions .primary').disabled && !document.querySelector('.configuration-import input[type=checkbox]').checked);
      document.querySelector('.configuration-import input[type=checkbox]').click(); await delay(50);
      document.querySelector('.configuration-import-actions .primary').click();
      await wait(() => !document.querySelector('.configuration-import'),'confirmed import');
      check('confirmation sends only selected eligible fingerprints and the reviewed digest', importRequests.length===1 && importRequests[0].fingerprints.join(',')==='import-new' && importRequests[0].targetDigest==='ui-fixture-digest');
      await wait(()=>toastByTitle('已导入 1 个配置与账号'),'confirmed one-item import notification');
      check('successful import reports a compact success notification with the exact imported count', !!toastByTitle('已导入 1 个配置与账号'));
      toastByTitle('已导入 1 个配置与账号').querySelector('[data-slot=toast-close]').click();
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
      check('default configuration fields are name URL and Key only', document.querySelectorAll('#provider-editor input').length === 3 && !document.querySelector('#provider-adapter') && document.querySelector('#provider-key').type === 'password');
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
      mutedProbe.style.color='var(--quiet)';document.body.append(mutedProbe);
      const mutedEvidence={selected:signedOutCard.getAttribute('aria-pressed'),disabled:signedOutCard.disabled,color:getComputedStyle(signedOutCard).color,expected:getComputedStyle(mutedProbe).color,hiddenReferenceColor:getComputedStyle(document.querySelector('[data-service=deepseek]')).color};mutedProbe.remove();
      check('confirmed signed-out subscription remains muted, selected and actionable '+JSON.stringify(mutedEvidence), mutedEvidence.selected==='true' && !mutedEvidence.disabled && mutedEvidence.color===mutedEvidence.expected);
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
      await wait(() => !document.querySelector('#configuration-accounts [data-account-id="official-chatgpt"]'), 'native account snapshot restored after UI fixture');

      document.querySelector('[data-subscription-service="grok"]').click(); await delay(150);
      const grokInstalled = (await window.xwxDeck.getSubscriptionAccounts()).grokInstalled !== false;
      check('Grok account action matches actual official CLI discovery', document.querySelector('.subscription-login-button').textContent.trim() === (grokInstalled ? '添加账号' : '安装 Grok Build'));
      check('subscription directory contains only implemented account sign-ins, never API presets', document.querySelectorAll('[data-subscription-service]').length === 5 && [...document.querySelectorAll('[data-subscription-service]')].every(button => ['chatgpt', 'grok', 'copilot', 'claude', 'cursor'].includes(button.dataset.subscriptionService)) && !document.querySelector('#configuration-accounts input[type=password]'));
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
        document.querySelector(`[data-subscription-service="${platform}"]`).click();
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
      document.querySelector('#provider-add').click(); await wait(()=>document.querySelector('[data-service="custom"]'),'Chinese service directory');
      document.querySelector('[data-service="custom"]').click(); await wait(()=>document.querySelector('#provider-name'),'Chinese service form');
      await fill('#provider-name','测试服务'); await fill('#provider-url',context.upstream); await fill('#provider-key','isolated-test-key');
      document.querySelector('#provider-editor button[type="submit"]').click(); await wait(()=>!document.querySelector('#add-configuration-dialog'),'Chinese service saved');
      const chinese=(await window.xwxDeck.getProviders()).connections.find(item=>item.displayName==='测试服务');
      check('Chinese display name creates an independent stable connection identity',chinese.id!=='测试服务'&&/^provider-[a-z0-9-]+$/.test(chinese.id));
      await dismissToasts(); document.getElementById('provider-edit-'+chinese.id).click(); await wait(()=>document.querySelector('#provider-name'),'Chinese service editor reopened');
      await fill('#provider-name','测试服务新名称'); document.querySelector('#provider-editor button[type="submit"]').click(); await wait(()=>!document.querySelector('#add-configuration-dialog'),'Chinese renamed card closed');
      const renamed=(await window.xwxDeck.getProviders()).connections;
      check('renaming the Chinese service preserves its stable ID without duplication',renamed.length===1&&renamed[0].id===chinese.id&&renamed[0].displayName==='测试服务新名称');
      await dismissToasts(); await window.xwxDeck.deleteProvider(chinese.id);

      document.querySelector('#provider-add').click(); await delay(150);
      check('reopening starts at complete service grid', document.querySelector('#configuration-services .configuration-grid') && !document.querySelector('#configuration-services .configuration-detail'));
      document.querySelector('[data-service="custom"]').click(); await delay(150);
      check('custom form has name URL and key with the accepted explicit protocol choice', !document.querySelector('.provider-advanced') && !document.querySelector('#provider-adapter') && document.querySelectorAll('#provider-editor input:not([type="hidden"]):not([aria-hidden="true"])').length===3 && document.querySelector('#provider-protocol'));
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
      check('explicit native fixture saves the expected model', (await window.xwxDeck.getCodexConfig()).compatible.model==='pilot-model');
      // Direct test-only RPC writes bypass the UI commit path. Use the actual
      // external-metadata refresh event before exercising the visible picker.
      window.dispatchEvent(new Event('xwxdeck:metadata-changed'));
      document.querySelector('.rail [data-page="models"]').click(); await delay(250);
      await dismissToasts();
      document.querySelector('[data-client-tab="codex"]').click();
      await wait(() => document.querySelector('[data-codex-model]')?.dataset.value==='pilot-model' && document.querySelector('[data-codex-model] button')?.disabled===false && document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]')?.textContent==='Native_Test', 'native fixture and visible model selection agree');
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
      document.querySelector('.rail [data-page="signal"]').click(); await delay(300);
      await window.xwxDeck.saveProvider({displayName:'Native_Second',baseUrl:context.upstream,bearerToken:'isolated-test-key',adapter:'responses',codexModel:'pilot-model'});
      document.querySelector('#captureBtn').click();
      await wait(() => document.querySelector('#captureBtn')?.getAttribute('aria-pressed') === 'true', 'native Trace enabled by existing dial');
      check('start Gateway through visible Trace control', (await window.xwxDeck.getState()).backgroundGatewayActive);
      const runningBase=(await window.xwxDeck.getState()).localBaseUrl;
      document.querySelector('.rail [data-page="models"]').click(); await delay(300);
      document.querySelector('[data-client-tab="codex"]').click(); await delay(150);
      const observeHotSwitch=()=>{for(const title of document.querySelectorAll('[data-slot=toast-title]')) {const notice=title.closest('[data-position]');if(notice?.closest('[aria-hidden=true]'))continue;const entry={title:title.textContent,description:notice?.querySelector('[data-slot=toast-description]')?.textContent};if(!hotSwitchNotices.some(previous=>previous.title===entry.title&&previous.description===entry.description))hotSwitchNotices.push(entry);}};
      const hotSwitchObserver=new MutationObserver(observeHotSwitch);hotSwitchObserver.observe(document.body,{childList:true,subtree:true,characterData:true});
      document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]').click(); await delay(100);
      await wait(()=>[...document.querySelectorAll('[role=option]')].some(v=>v.textContent.includes('Native_Second')), 'new service option');
      [...document.querySelectorAll('[role=option]')].find(v=>v.textContent.includes('Native_Second')).click();
      await wait(()=>hotSwitchNotices.some(notice=>notice.title==='模型服务已切换'), 'hot switch toast');
      hotSwitchObserver.disconnect();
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
      const latestNativeIntent = await window.xwxDeck.getCodexConfig();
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

      await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeCloseWindow', args: [] }); await delay(200);
      const hidden = await window.__TAURI__.core.invoke('pilot_rpc', { method: 'smokeRequest', args: [true] });
      check('background request after visible close control hides window', hidden.status === 200 && !hidden.visibleDuringRequest);
      await delay(300);
      document.querySelector('#stopCaptureBtn').click();
      await wait(() => document.querySelector('#captureBtn')?.getAttribute('aria-pressed') === 'false', 'native Trace stopped by existing dial');
      const stopped = await window.xwxDeck.getState();
      check('stop Gateway through visible Trace control', !stopped.backgroundGatewayActive && !stopped.tracingEnabled);
      const directAfterNativeTrace = await window.xwxDeck.getCodexConfig();
      check('stop restores the latest explicit service model and authentication choice without rolling back to the pre-Trace snapshot',
        directAfterNativeTrace.activeBaseUrl === context.upstream &&
        directAfterNativeTrace.mode === 'compatible' &&
        directAfterNativeTrace.compatible.model === 'pilot-model' &&
        directAfterNativeTrace.authMode === latestNativeIntent.authMode &&
        (await window.xwxDeck.getProviders()).selected.codex === 'Native_Second');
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
    for (const [name, locale] of [['繁體中文','zh-TW'],['日本語','ja'],['한국어','ko'],['Français','fr'],['Deutsch','de'],['Español','es'],['Português (Brasil)','pt-BR'],['English','en']]) await chooseLanguage(name, locale);
    await wait(() => document.documentElement.lang === 'en' && document.querySelector('#page-settings').textContent.includes('Application'), 'English rendered');
    check('English switch is saved in native preferences', (await window.xwxDeck.getState()).language === 'en');
    check('language switching preserves theme, client tabs and named services', document.documentElement.dataset.theme === 'day' && (await window.xwxDeck.getModelClients()).includes('opencode') && (await window.xwxDeck.getProviders()).connections.some(item => item.displayName === 'Native_Second'));
    document.querySelector('.rail [data-page="models"]').click(); await delay(150);
    await wait(()=>document.querySelector('#page-models .page-head h1')?.textContent==='Models' && document.querySelector('.models-manage-clients')?.textContent.includes('Manage clients'), 'current translated model page and shared controls');
    check('model page and shared controls update without remounting the selected client', document.querySelector('#page-models .page-head h1').textContent==='Models' && document.querySelector('.models-manage-clients').textContent.includes('Manage clients') && !document.querySelector('.models-manage-clients').disabled && document.querySelector('[data-client-tab="codex"]').getAttribute('aria-selected')==='true' && document.querySelector('[data-codex-model]')?.dataset.value==='pilot-model' && (await window.xwxDeck.getProviders()).active.codex==='Native_Second' && (await window.xwxDeck.getCodexConfig()).compatible.model==='pilot-model');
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
    const currentParts=(await window.xwxDeck.getUpdateState()).currentVersion.split('.').map(Number);
    const expectedUpdate=currentParts[0]+'.'+currentParts[1]+'.'+(currentParts[2]+1);
    await wait(()=>document.body.textContent.includes('XwX Deck '+expectedUpdate+' 可更新')&&document.body.textContent.includes('立即下载'), 'update notification while automatic updates disabled');
    check('new release notification includes manual download with automatic updates disabled', (await window.xwxDeck.getState()).automaticUpdates===false);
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
    check('backup sheet uses opacity feedback without a slide', !getComputedStyle(document.querySelector('#backupsSheet')).transitionProperty.includes('transform'));
    document.querySelector('#backupsSheet button[aria-label="关闭备份"]').click();
    await wait(() => !document.querySelector('#backupsSheet'), 'backup sheet closed');
    await delay(120);
    const entryAfter = document.querySelector('#backupEntry').getBoundingClientRect();
    check('backup entry keeps its grid position after interaction '+JSON.stringify({ before: entryBefore.toJSON(), after: entryAfter.toJSON() }), Math.abs(entryBefore.x-entryAfter.x)<.5 && Math.abs(entryBefore.y-entryAfter.y)<.5);
    check('ordinary buttons do not animate scale or position', !getComputedStyle(document.querySelector('#backupEntry')).transitionProperty.includes('transform'));
    check('no framework overlay', !document.querySelector('vite-error-overlay, nextjs-portal'));
    check('console health', window.__pilotErrors.length === 0);
    const report = { passed: environmentBlocks.length===0, environmentBlocks, checks, layerEvidence, keyMetrics, hotSwitchNotices, title: document.title, url: location.href, viewport: { width: innerWidth, height: innerHeight }, runtime: document.body.dataset.runtime, errors: window.__pilotErrors, userAgent: navigator.userAgent };
    await window.__TAURI__.core.invoke('pilot_smoke_report', { report });
  } catch (error) {
    await window.__TAURI__.core.invoke('pilot_smoke_report', { report: { passed: false, checks, layerEvidence, keyMetrics, hotSwitchNotices, error: String(error), modelUi: { notices:[...document.querySelectorAll('[data-position]:not([aria-hidden=true])')].map(notice=>({title:notice.querySelector('[data-slot=toast-title]')?.textContent,description:notice.querySelector('[data-slot=toast-description]')?.textContent})), selectedService:document.querySelector('button[aria-label="ChatGPT 使用的模型服务"]')?.textContent, nativeProviders:await window.xwxDeck.getProviders().then(value=>({selected:value.selected,active:value.active,warning:value.warning})).catch(String), nativeModel:await window.xwxDeck.getCodexConfig().then(value=>({mode:value.mode,model:value.compatible?.model,warning:value.warning,activeBaseUrl:value.activeBaseUrl})).catch(String), nativeTrace:await window.xwxDeck.getState().then(value=>({tracingEnabled:value.tracingEnabled,backgroundGatewayActive:value.backgroundGatewayActive,localBaseUrl:value.localBaseUrl,lastError:value.lastError})).catch(String), selection:document.querySelector('[data-codex-model]')?.dataset.value, trigger:[...document.querySelectorAll('[data-codex-model] button')].map(button=>({text:button.textContent,disabled:button.disabled,expanded:button.getAttribute('aria-expanded'),rect:button.getBoundingClientRect().toJSON()})), menus:[...document.querySelectorAll('.model-choice-positioner')].map(menu=>({hidden:menu.hidden,opacity:getComputedStyle(menu).opacity,rect:menu.getBoundingClientRect().toJSON(),items:[...menu.querySelectorAll('[role=option]')].map(item=>item.textContent)})) }, errors: window.__pilotErrors } });
  }
})();
