export type ModelProtocol =
  | 'anthropic-messages' | 'openai-responses' | 'chat-completions' | 'gemini';
export type ModelCatalogEndpointKind = 'openai' | 'anthropic' | 'gemini';
export type ModelClient = import('./edition').EditionProviderClient | 'claude' | 'codex';
export type ModelCapabilitySource = 'provider' | 'codex' | 'probed' | 'compatible' | 'official' | 'models.dev' | 'builtin' | 'fallback';
export type ModelCapabilityField =
  | 'contextWindow'
  | 'maxOutputTokens'
  | 'inputModalities'
  | 'vision'
  | 'reasoning'
  | 'toolCalling'
  | 'structuredOutput'
  | 'interleavedThinking';

export interface ModelCatalogEntry {
  readonly id: string;
  readonly lifecycleStatus?: string;
  readonly runtimeRetired?: boolean;
  readonly providerPrice?: Readonly<Record<string, unknown>>;
  readonly displayName?: string;
  readonly modelVersion?: string;
  readonly created?: number;
  readonly domain?: string;
  readonly taskTypes?: readonly string[];
  readonly modelKind?: string;
  readonly providerFeatures?: Readonly<Record<string, Readonly<Record<string, boolean>>>>;
  readonly maxInputTokens?: number;
  readonly recommendedContextWindow?: number;
  readonly maxReasoningTokens?: number;
  readonly outputModalities?: readonly string[];
  readonly temperature?: boolean;
  readonly reasoningOptions?: readonly unknown[];
  readonly interleavedField?: string;
  readonly vendor: string;
  readonly configuredFallback?: boolean;
  readonly protocols: readonly ModelProtocol[];
  readonly protocolsDeclared?: boolean;
  readonly catalogEndpoints?: readonly ('openai' | 'anthropic' | 'gemini')[];
  readonly officialProtocols?: readonly ModelProtocol[];
  readonly vision?: boolean;
  readonly clients: readonly ModelClient[];
  readonly reasoningLevels?: readonly string[];
  readonly defaultReasoningLevel?: string;
  readonly contextWindow?: number;
  /** Explicit operational context limit for a multi-window variant (e.g. 272K vs 1M). */
  readonly variantContextWindow?: number;
  /** Role of a multi-window variant so the picker distinguishes default vs extended choices. */
  readonly variantContextRole?: 'recommended' | 'extended' | 'custom';
  /** Codex's operational default, distinct from the service's model capacity. */
  readonly codexContextWindow?: number;
  readonly codexContextWindowSource?: 'provider' | 'codex' | 'models.dev' | 'fallback';
  /** Effective Codex controls, with service/client/fallback provenance. */
  readonly codexCompatibility?: {
    readonly values: Readonly<Record<string, boolean | number | string>>;
    readonly sources: Readonly<Record<string, 'provider' | 'codex' | 'fallback' | 'protocol'>>;
    readonly restrictions: Readonly<Record<string, string>>;
  };
  readonly maxOutputTokens?: number;
  readonly inputModalities?: readonly string[];
  readonly reasoning?: boolean;
  readonly toolCalling?: boolean;
  readonly structuredOutput?: boolean;
  readonly interleavedThinking?: boolean;
  readonly capabilitySources?: Partial<Record<ModelCapabilityField, ModelCapabilitySource>>;
  readonly missingCapabilities?: readonly ModelCapabilityField[];
}
