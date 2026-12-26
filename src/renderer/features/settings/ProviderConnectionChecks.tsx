import { Button } from '@/components/ui/button';
import { RefreshButton } from '@/components/ui/refresh-button';
import * as React from 'react';
import { Check } from 'lucide-react';
import { SearchInput } from '@/components/ui/search-input';
import { t, useLanguage } from '@/lib/i18n';
import { useBridge } from '@/bridge/store';
import { useScrollFadeRef } from '@/lib/usePageScroll';
import { showToast } from '@/lib/toast';
import { modelCatalogFailureMessage } from '../../../shared/modelCatalogError';
import type { ProviderConnection, ProviderValidationResult } from '../../../shared/providers';
import type { ModelCatalogEntry } from '@/bridge/types';
import { isUnavailableModel, isNonConversationalModel } from '../../../shared/modelAvailability';

function validationMessage(result: ProviderValidationResult): string {
  if (result.failureReason === 'refused') return t('服务商拒绝了此测试请求，请核对服务商策略后重试');
  if (result.failureReason === 'empty-response') return t('请求未返回文本，请重试或核对模型服务状态');
  if (result.failureReason === 'model-not-enabled') return t('此账号尚未开通该模型，请到服务商控制台开通');
  if (result.failureReason === 'endpoint-required') return t('此账号不能直接使用模型 ID，请填写有权限的推理接入点 ID');
  if (result.failureReason === 'model-not-found') return t('模型或推理接入点不存在，或此账号无权访问');
  if (result.failureReason === 'endpoint-not-found') return t('接口路径不存在，请核对基础地址和协议');
  if (result.failureReason === 'not-found') return t('接口或模型不存在，请核对协议、模型 ID 和访问权限');
  if (result.status === 'unavailable' && result.httpStatus) return `${t('连接测试未通过，请检查地址或网络后重试')} (HTTP ${result.httpStatus})`;
  if (result.failureReason === 'timeout') return t('请求超时，请重试或核对模型服务状态');
  switch (result.status) {
    case 'valid': return t('模型请求通过');
    case 'authentication-error': return t('密钥无效或权限不足');
    case 'model-error': return t('此模型不可用');
    case 'reachable': return t('接口可达，尚未验证模型请求');
    case 'suggestion': return t('请核对接口地址和协议，配置未更改');
    default: return t('连接测试未通过，请检查地址或网络后重试');
  }
}

/** Catalog reads are automatic. Model requests remain explicit and never change routing. */
export function ProviderConnectionChecks({ provider, disabled, draftChanged }: {
  provider: ProviderConnection; disabled: boolean; draftChanged: boolean;
}): React.ReactElement {
  useLanguage();
  const { api } = useBridge();
  const [models, setModels] = React.useState<readonly ModelCatalogEntry[] | null>(null);
  const [loading, setLoading] = React.useState(true);
  const [catalogError, setCatalogError] = React.useState('');
  const [query, setQuery] = React.useState('');
  const [pendingModel, setPendingModel] = React.useState<string | null>(null);
  const [results, setResults] = React.useState<Record<string, ProviderValidationResult>>({});
  const catalogGeneration = React.useRef(0);
  const testGeneration = React.useRef(0);
  const testLock = React.useRef(false);
  const catalogLock = React.useRef(false);
  const listScrollRef = useScrollFadeRef('y');
  const loadModels = React.useCallback(async (refresh = true) => {
    if (catalogLock.current) return;
    const generation = ++catalogGeneration.current;
    catalogLock.current = true; setLoading(true); setCatalogError('');
    try {
      const result = await api.fetchProviderModels({ providerId: provider.id, refresh });
      if (generation === catalogGeneration.current) setModels([...new Map(result.map(model => [model.id, model])).values()]);
    } catch (error) {
      if (generation === catalogGeneration.current) setCatalogError(modelCatalogFailureMessage(error));
    } finally {
      if (generation === catalogGeneration.current) { catalogLock.current = false; setLoading(false); }
    }
  }, [api, provider.id, provider.baseUrl, provider.bearerToken, provider.adapter]);
  React.useEffect(() => {
    catalogLock.current = false;
    testLock.current = false; setPendingModel(null); setResults({}); setModels(null); setQuery('');
    void loadModels();
    return () => { catalogGeneration.current++; testGeneration.current++; };
  }, [loadModels, provider.codexModel]);
  React.useEffect(() => {
    const changed = () => { void loadModels(false); };
    window.addEventListener('xwxdeck:metadata-changed', changed);
    return () => window.removeEventListener('xwxdeck:metadata-changed', changed);
  }, [loadModels]);
  async function test(model: string) {
    if (disabled || testLock.current) return;
    if (draftChanged) { showToast(t('请先保存修改，再进行测试'), 'info'); return; }
    const generation = ++testGeneration.current;
    testLock.current = true; setPendingModel(model);
    try {
      const result = await api.validateProvider({ providerId: provider.id, model });
      if (generation !== testGeneration.current || result.status === 'stale') return;
      setResults(previous => ({ ...previous, [model]: result }));
    } catch {
      if (generation === testGeneration.current) setResults(previous => ({ ...previous, [model]: { status: 'unavailable', providerId: provider.id, providerName: provider.displayName } }));
    } finally {
      if (generation === testGeneration.current) { testLock.current = false; setPendingModel(null); }
    }
  }
  const ids = models?.filter(model => !isUnavailableModel(model) && !isNonConversationalModel(model)).map(model => model.id) ?? [];
  const defaultModel = provider.codexModel || provider.claudeModels.sonnet;
  const retainedEntry = models?.find(model => model.id === defaultModel);
  const retainedModel = defaultModel && !isUnavailableModel(retainedEntry ?? {}) && !isNonConversationalModel(retainedEntry ?? { id: defaultModel }) && !ids.includes(defaultModel) ? defaultModel : null;
  const allModels = retainedModel ? [retainedModel, ...ids] : ids;
  const filterEnabled = allModels.length > 12;
  const effectiveQuery = filterEnabled ? query.trim().toLocaleLowerCase() : '';
  const filteredModels = allModels.filter(id => id.toLocaleLowerCase().includes(effectiveQuery));
  return <section id="provider-models-panel" className="provider-models-panel" role="tabpanel" aria-labelledby="provider-models-tab">
    <div className="provider-models-toolbar">
      <span className="provider-models-count" role="status">{loading && !models ? t('正在读取…') : models ? t('{0} 个模型', ids.length) : t('模型列表')}</span>
      <RefreshButton id="provider-read-models" label={t('刷新模型列表')} size={15} busy={loading} disabled={disabled} onClick={() => void loadModels()} />
    </div>
    {catalogError && <p className="provider-models-notice" role="status">{catalogError}</p>}
    {filterEnabled && <SearchInput className="provider-models-filter" label={t('筛选模型')} value={query} onChange={event => setQuery(event.target.value)} />}
    <ul ref={listScrollRef} className="provider-models-list" aria-label={t('模型列表')} aria-busy={loading}>
      {filteredModels.map(model => {
        const result = results[model];
        const valid = result?.status === 'valid';
        return <li key={model} className="provider-model-row">
          <div className="provider-model-identity"><span className="provider-model-name">{model}</span>{model === retainedModel && !loading && <span className="provider-model-retained">{t('不在目录')}</span>}{result && !valid && <span className="provider-model-error" role="status">{validationMessage(result)}</span>}</div>
          <div className="provider-model-action">{valid && <span className="provider-model-passed" role="status" title={t('模型请求通过')}><Check size={14} aria-hidden="true" />{t('可用')}</span>}<Button variant="ghost" size="sm" type="button" className="provider-text-action" reserveLabel={t('测试中…')} aria-label={t('测试模型 {0}', model)} title={t('测试模型不会改变默认模型')} disabled={disabled || pendingModel !== null} onClick={() => void test(model)}>{t(pendingModel === model ? '测试中…' : '测试')}</Button></div>
        </li>;
      })}
      {!loading && !filteredModels.length && <li className="provider-models-empty">{effectiveQuery ? t('没有匹配的模型') : catalogError ? null : t('此服务未公开模型列表')}</li>}
    </ul>
  </section>;
}
