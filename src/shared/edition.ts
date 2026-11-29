export const storageKeys = {theme:'xwx-deck.theme',language:'xwx-deck.language',sidebar:'xwx-deck.sidebar',onboarding:'xwx-deck.onboardingSeen',onboardingProgress:'xwx-deck.onboardingProgress.v1'} as const;
export const historyProviderLabels: Readonly<Record<string,string>> = {xwx_deck:'XwX Deck'};
export type EditionProviderAdapter = never;
export type EditionProviderClient = 'excel';
export interface EditionProviderFields {}
export const providerClients = ['codex','claude','excel'] as const;
export const automaticAdapters: readonly string[] = ['auto'];
export function legacyProviderId(_provider: EditionProviderFields): string { return 'xwx_deck'; }
export function initialConnections(): import('./providers').ProviderConnection[] { return []; }

export type EditionDirectoryKind = 'config';
export function legacyCatalogProtocol(provider: {adapter?:string}|undefined, entry:import('./model-catalog').ModelCatalogEntry):import('./codex-protocol-policy').CodexProtocol|undefined {return undefined;}

export const editionProviderPresets=[] as const;
export const editionDefaultProviderPreset='deepseek';

export interface EditionTraceFields {}
export const traceCompatibility = {"storageKeys":{"route":"xwxTraceView","sections":"xwxTraceSections","metrics":"xwxTraceMetricsOpen","columns":"xwxTraceDashCols"},"legacyColumnsKey":null,"legacyColumnDefaults":{},"derivedContextKey":null,"compactionPrefixes":["xwxc1:"]} as const;
