export function registerEditionBridge({bridge,rpc,native,subscribe,publish}:{bridge:any;rpc:any;native:any;subscribe:any;publish:any}):void {
 for(const method of ['getSyncConfig','saveSyncConfig','previewConfigSync','runConfigSync','getConfigSyncProgress','discoverConfigSyncWorkspace','openConfigSyncPath','convertExcelToMarkdown','deviceConsole','chooseExcelFiles','convertExcelFiles','cancelExcelConversion','openExcelOutput','readExcelOutput'])bridge[method]=(...args:any[])=>rpc(method,args);
 bridge.onExcelProgress=(listener:any)=>subscribe('excelProgress',listener);
 bridge.onDeviceConsole=(listener:any)=>subscribe('deviceConsole',listener);
 native.event.listen('xwxdeck-device-console',(event:any)=>publish('deviceConsole',event.payload));
 bridge.onConfigSyncAuto=(listener:any)=>subscribe('configSyncAuto',listener);
 native.event.listen('xwxdeck-sync-auto',(event:any)=>publish('configSyncAuto',event.payload));
 bridge.getPathForFile=()=>'';
 native.event.listen('xwxdeck-excel-progress',(event:any)=>publish('excelProgress',event.payload));
 native.event.listen('tauri://drag-drop',(event:any)=>{const paths=event.payload?.paths;if(Array.isArray(paths))window.dispatchEvent(new CustomEvent('xwxdeck:excel-native-drop',{detail:paths}));});
}
