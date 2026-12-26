import { automaticAdapters, legacyCatalogProtocol } from './edition';
import type { ModelCatalogEntry } from './model-catalog';
import type { ClientRouteRequirement, ProviderConnection, TraceRequirementReason } from './providers';

export function snapshotRouteRequirement(snapshot: {
  readonly traceRequired?: boolean;
  readonly traceRequirementReason?: TraceRequirementReason;
  readonly directSupported?: boolean;
  readonly model?: string;
  readonly wire?: string;
}, model: string): ClientRouteRequirement | undefined {
  if (typeof snapshot.traceRequired !== 'boolean' || !snapshot.traceRequirementReason
    || (snapshot.model !== undefined && snapshot.model !== model)) return undefined;
  return { traceRequired: snapshot.traceRequired, reason: snapshot.traceRequirementReason,
    directSupported: snapshot.directSupported === true, model, wire: snapshot.wire ?? '' };
}

/** A native protocol can still use a Gateway by the owner's identity policy. */
export function routeTraceNotice(
  route: ClientRouteRequirement | undefined,
  traceEnabled: boolean,
  clientTraceEnabled = true,
) {
  if (!route?.traceRequired || (traceEnabled && clientTraceEnabled)) return undefined;
  const clientOnly = traceEnabled && !clientTraceEnabled;
  if (route.reason === 'preserve-official-login' && route.directSupported) return {
    label: '保留官方登录',
    description: '当前开启了“保留官方登录”，第三方请求需要通过 Deck 转发。\n如需直连，可在模型页关闭“保留官方登录”。',
    startTrace: true,
  };
  if (route.reason === 'subscription-authentication') return {
    label: '需 Trace',
    description: clientOnly
      ? '此连接需要 Deck 提供认证，请在 Trace 中开启此客户端后使用。'
      : '此连接需要 Deck 提供认证，请开启 Trace 后使用。',
    startTrace: true,
  };
  if (route.reason === 'protocol-conversion') return {
    label: '需 Trace',
    description: clientOnly
      ? '此模型与客户端使用的协议不同，请在 Trace 中开启此客户端以在本地转换请求。'
      : '此模型与客户端使用的协议不同，需要开启 Trace 在本地转换请求。',
    startTrace: true,
  };
  return undefined;
}

export type CodexProtocol = 'responses' | 'chat-completions' | 'anthropic-messages' | 'gemini';
type ProtocolConnection = Pick<ProviderConnection, 'codexApiFormat'> & Partial<Pick<ProviderConnection, 'adapter' | 'subscriptionAccountId' | 'codexNativeOfficial' | 'codexNativeAuth'>>;
function explicitProtocol(adapter: string | undefined): CodexProtocol | undefined {
  return adapter === 'responses' || adapter === 'chat-completions' || adapter === 'anthropic-messages' || adapter === 'gemini'
    ? adapter : undefined;
}
function unknownAdapter(adapter: ProviderConnection['adapter'] | undefined): boolean {
  return !!adapter && !explicitProtocol(adapter) && adapter !== 'auto' && !automaticAdapters.includes(adapter);
}

/** Use the same precedence as the Gateway's model route, including automatic providers. */
export function providerRequiresTrace(
  provider: ProtocolConnection | undefined,
  modelId: string,
  catalog: readonly ModelCatalogEntry[] = []
): boolean {
  if (provider?.codexNativeOfficial === true) return false;
  if (provider?.subscriptionAccountId && provider.codexNativeAuth !== true) return true;
  return resolveProviderCodexProtocol(provider, modelId, catalog) !== 'responses';
}

export function resolveProviderCodexProtocol(
  provider: ProtocolConnection | undefined,
  modelId: string,
  catalog: readonly ModelCatalogEntry[] = []
): CodexProtocol | undefined {
  const explicit = explicitProtocol(provider?.adapter);
  if (explicit) return explicit;
  if (unknownAdapter(provider?.adapter)) return undefined;
  const entry = catalog.find(model => model.id === modelId);
  const fallback = provider?.codexApiFormat ?? 'responses';
  if (!entry) return fallback;
  if (entry.protocolsDeclared) return resolveCatalogCodexProtocol(entry, fallback);
  // An Anthropic-only directory publishes a Messages route. The OpenAI
  // directory does not distinguish Responses from Chat; 兼容服务 serves what
  // the official API does, so the owner's published protocols decide, and
  // the connection default applies only when those are unknown.
  if (entry.catalogEndpoints) {
    if (entry.catalogEndpoints.length > 0 && !entry.catalogEndpoints.includes('openai')) {
      if (entry.catalogEndpoints.includes('anthropic')) return 'anthropic-messages';
      if (entry.catalogEndpoints.includes('gemini')) return 'gemini';
      return fallback;
    }
    return officialOpenAiProtocol(entry) ?? fallback;
  }
  return legacyCatalogProtocol(provider,entry) ?? fallback;
}

/**
 * Codex speaks Responses. Use it whenever published, regardless of model name;
 * otherwise select an existing bridge. Missing metadata uses the connection.
 */
export function resolveCatalogCodexProtocol(entry: ModelCatalogEntry, fallback: CodexProtocol = 'responses'): CodexProtocol {
  const protocols = new Set(entry.protocols);
  if (protocols.has('openai-responses')) return 'responses';
  if (protocols.has('anthropic-messages')) return 'anthropic-messages';
  if (protocols.has('chat-completions')) return 'chat-completions';
  if (protocols.has('gemini')) return 'gemini';
  return fallback;
}

export type ClaudeModelProtocol = 'anthropic-messages' | 'responses' | 'chat-completions' | 'gemini';

const VSCODE_DIRECT_PROTOCOLS = new Set([
  'responses',
  'openai-responses',
  'anthropic-messages',
  'messages',
  'chat-completions',
]);

/** Whether a VS Code Copilot Chat model requires Trace (local Gateway) to run. */
export function vscodeModelRequiresTrace(
  provider: Partial<Pick<ProviderConnection, 'adapter' | 'subscriptionAccountId'>> | undefined,
  entry: Pick<ModelCatalogEntry, 'protocols'> | undefined
): 'subscription-authentication' | 'protocol-conversion' | undefined {
  if (provider?.subscriptionAccountId) return 'subscription-authentication';
  if (provider?.adapter === 'gemini') return 'protocol-conversion';
  if (entry?.protocols?.length && !entry.protocols.some(protocol => VSCODE_DIRECT_PROTOCOLS.has(protocol))) {
    return 'protocol-conversion';
  }
  return undefined;
}

/**
 * How a Claude client reaches this model. Messages is native; Responses and
 * Chat Completions and Gemini go through the local Gateway's bridge (needs Trace).
 * Undefined: the model cannot serve a Claude conversation.
 */
export function resolveClaudeModelProtocol(
  provider: Partial<Pick<ProviderConnection, 'adapter' | 'codexApiFormat'>> | undefined,
  entry: ModelCatalogEntry
): ClaudeModelProtocol | undefined {
  if (isKnownNonConversationalModel(entry.id)) return undefined;
  const explicit = explicitProtocol(provider?.adapter);
  if (explicit) return explicit;
  if (unknownAdapter(provider?.adapter)) return undefined;
  const protocols = new Set(entry.protocols);
  const official = new Set(entry.officialProtocols ?? []);
  if (
    protocols.has('anthropic-messages')
    || (!entry.protocolsDeclared && official.has('anthropic-messages'))
  ) return 'anthropic-messages';
  if (protocols.has('openai-responses')) return 'responses';
  if (protocols.has('chat-completions')) return 'chat-completions';
  if (protocols.has('gemini') || entry.catalogEndpoints?.length === 1 && entry.catalogEndpoints[0] === 'gemini') return 'gemini';
  if (entry.protocolsDeclared || protocols.size) return undefined;
  // 兼容服务's OpenAI directory does not say which OpenAI protocol a model
  // speaks. Like Codex: the official API's published protocols decide, else
  // the connection default (Responses unless set to Chat); never the name.
  if (entry.catalogEndpoints && (entry.catalogEndpoints.length === 0 || entry.catalogEndpoints.includes('openai'))) {
    const preferred = provider?.codexApiFormat === 'chat-completions' ? 'chat-completions' : 'responses';
    return officialOpenAiProtocol(entry) ?? preferred;
  }
  return undefined;
}

/**
 * The OpenAI protocol the model's official API publishes, preferring the
 * connection's choice when both are available. Undefined when unknown.
 */
function officialOpenAiProtocol(
  entry: ModelCatalogEntry
): CodexProtocol | undefined {
  const official = new Set(entry.officialProtocols ?? []);
  const responses = official.has('openai-responses');
  const chat = official.has('chat-completions');
  if (responses) return 'responses';
  if (official.has('anthropic-messages')) return 'anthropic-messages';
  return chat ? 'chat-completions' : undefined;
}

/** Models whose published purpose is not a conversational coding-agent turn. */
export function isKnownNonConversationalModel(modelId: string): boolean {
  const normalized = modelId.trim().toLowerCase();
  return /^text-embedding(?:-|$)/.test(normalized)
    || /^gpt-image(?:-|$)/.test(normalized)
    || normalized === 'qwen-vl-ocr';
}

/** Conservative boundary for models accepted by the official ChatGPT/OpenAI service. */
export function isOfficialCodexModelId(modelId: string): boolean {
  const normalized = modelId.trim().toLowerCase();
  if (normalized === 'codex-auto-review') return false;
  return /^(?:gpt-|chatgpt-|codex-|computer-use-|o\d(?:-|$))/.test(normalized);
}
