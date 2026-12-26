import { RefreshCw, Wrench } from 'lucide-react';
import { SyncPage } from './tools/SyncPage';
import { ToolsPage } from './tools/ToolsPage';
import type { ProviderConnection } from '../../shared/providers';
export type EditionPageId = 'sync' | 'tools';
export const editionNavItems = [{id:'sync' as const,label:'同步',tip:'同步',Icon:RefreshCw},{id:'tools' as const,label:'工具',tip:'工具',Icon:Wrench}];
export function EditionPages({activePage}:{activePage:string}) { return <><SyncPage active={activePage==='sync'}/><ToolsPage active={activePage==='tools'}/></>; }
export function EditionOverlays() { return null; }
export function renderEditionSurface(_surface: string | undefined): null { return null; }
export function ProviderExtras(_props:{provider?:ProviderConnection;active:boolean}) { return null; }
export function editionProviderIcon(_kind:string|undefined): string | undefined { return undefined; }

export type EditionProviderIconKind=never;
export function editionProviderKind(_url:string):EditionProviderIconKind|undefined {return undefined;}
