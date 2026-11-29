import type { XwXDeckApi, ConfigSyncProfilesConfig } from '../bridge/types';
import type { BridgePatch } from '../bridge/store';
export interface EditionBridgeState { readonly syncConfig: ConfigSyncProfilesConfig | null }
export const initialBridgeState: EditionBridgeState = {syncConfig:null};
export function loadEditionState(api: XwXDeckApi, load: <T>(request:()=>Promise<T>, label:string, apply:(value:T)=>BridgePatch)=>void): void {
  if(api.getSyncConfig) load(()=>api.getSyncConfig(),'加载同步配置',syncConfig=>({syncConfig}));
}
