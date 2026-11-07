(async()=>{
 const checks=[],rpc=(method,...args)=>window.__TAURI__.core.invoke('pilot_rpc',{method,args}),delay=ms=>new Promise(r=>setTimeout(r,ms));
 const wait=async(test,label)=>{for(let n=0;n<240;n++){if(await test())return;await delay(50);}throw Error(label);};
 const check=(label,value)=>{if(!value)throw Error(label);checks.push(label);};
 const dialog=()=>document.querySelector('[role=alertdialog]');
 const running=async()=>{const state=await window.xwxDeck.getState();return state.tracingEnabled&&state.activeRequests>0;};
 try{
  await wait(()=>document.querySelector('.tour-skip'),'guide ready');document.querySelector('.tour-skip').click();await wait(()=>!document.querySelector('#onboarding-setup,.tour-root'),'guide closed');
  document.querySelector('#captureBtn').click();await wait(async()=>(await window.xwxDeck.getState()).tracingEnabled,'Trace enabled');
  const held=rpc('smokeRequest').catch(()=>null);await wait(running,'actual ongoing request');
  check('fixture has an actual unfinished streamed request',await running());
  await rpc('closeWindow');await wait(async()=>!(await rpc('smokeManagerWindow')).visible,'manager hidden');
  check('closing the manager hides without confirmation and preserves the active request',!dialog()&&await running());
  await rpc('smokeManagerWindow','show');await wait(async()=>(await rpc('smokeManagerWindow')).visible,'manager restored');
  check('restoring the manager preserves the unfinished streamed request',await running());
  document.querySelector('#stopCaptureBtn').click();await wait(async()=>!(await window.xwxDeck.getState()).tracingEnabled,'direct stop complete');await held;
  check('the visible stop control interrupts the actual stream without confirmation',!dialog()&&(await window.xwxDeck.getState()).activeRequests===0);
  check('stop restores the selected direct route',(await window.xwxDeck.getCodexConfig()).activeBaseUrl===(await rpc('smokeContext')).upstream);
  await wait(()=>!document.querySelector('.idle-state')?.inert&&!document.body.dataset.traceSwitching,'Trace can restart');document.querySelector('#captureBtn').click();await wait(async()=>(await window.xwxDeck.getState()).tracingEnabled,'Trace restarted');
  void rpc('smokeRequest').catch(()=>null);await wait(running,'second ongoing stream');
  check('an active exit starts with a real unfinished request and no dialog',!dialog()&&await running());
  check('renderer remains healthy through direct stop and restart',window.__pilotErrors.length===0);
  const report={suite:'windows-active-reminders',passed:true,checks,actualOngoingRequests:true,gatewayBase:(await window.xwxDeck.getState()).localBaseUrl};
  await window.__TAURI__.core.invoke('pilot_smoke_report',{report});
  if(!(await rpc('smokeContext')).physical)void rpc('smokeRequestExit').catch(()=>{});
 }catch(error){await window.xwxDeck.toggleTracing(false,true).catch(()=>{});await window.__TAURI__.core.invoke('pilot_smoke_report',{report:{suite:'windows-active-reminders',passed:false,checks,error:String(error)}});}
})();
