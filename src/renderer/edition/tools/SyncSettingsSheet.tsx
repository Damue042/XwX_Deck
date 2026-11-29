import * as React from 'react';
import { Plus, Settings2, Trash2 } from 'lucide-react';
import { SaveStatus, SidePanel, SidePanelTrigger, useSaveStatus } from '@/components/ui/side-panel';
import { Button } from '@/components/ui/button';
import { InputPrimitive } from '@/components/ui/input';
import { Switch } from '@/components/ui/switch';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { ChoiceSelect } from '@/components/ui/choice-select';
import { useBridge } from '@/bridge/store';
import type { ModelCatalogEntry } from '@/bridge/types';
import { codexModelCatalog, selectableModelIds } from '@/features/models/ModelPicker';
import { showErrorToast } from '@/lib/toast';
import type { ConfigSyncModelMapping, ConfigSyncModelRule, ConfigSyncProfilesConfig, ConfigSyncReasoningEffort } from '../types';

const EFFORTS: readonly ConfigSyncReasoningEffort[] = ['low', 'medium', 'high', 'xhigh'];
const FALLBACK: ConfigSyncModelMapping = { defaultReasoningEffort: 'high', rules: [] };

export type SyncSettingsPatch = Pick<ConfigSyncProfilesConfig, 'autoSync' | 'modelMapping'>;

/** Edits global sync settings. Every change is saved at once; defaults stay implicit until edited. */
export function SyncSettingsSheet({ config, disabled, onSave }: {
  config: ConfigSyncProfilesConfig | null;
  disabled: boolean;
  onSave: (patch: SyncSettingsPatch) => Promise<boolean>;
}): React.ReactElement {
  const status = useSaveStatus();
  const save = (patch: SyncSettingsPatch) => { void status.track(onSave(patch)); };
  const defaults = config?.defaultModelMapping ?? FALLBACK;
  const saved = config?.modelMapping ?? defaults;
  const [open, setOpen] = React.useState(false);
  const { api, providers } = useBridge();
  const provider = providers?.connections.find(p => p.id === providers.active.codex);
  const providerId = provider?.id;
  const [catalog, setCatalog] = React.useState<{ providerId: string; entries: readonly ModelCatalogEntry[] }>();
  const [retry, retryCatalog] = React.useReducer(n => n + 1, 0);
  React.useEffect(() => {
    if (!open || !providerId) return;
    let current = true;
    const load = async () => {
      try {
        for (const refresh of [false, true]) {
          const entries = await api.fetchProviderModels({ providerId, refresh });
          if (!current) return;
          setCatalog({ providerId, entries });
        }
      } catch (error) {
        if (current) showErrorToast('无法读取模型列表', error, 'sync-provider-models', {
          actionProps: { children: '重试', onClick: retryCatalog }
        });
      }
    };
    void load();
    return () => { current = false; };
  }, [api, open, providerId, provider?.adapter, provider?.baseUrl, provider?.bearerToken, retry]);
  const [mapping, setMapping] = React.useState<ConfigSyncModelMapping>(saved);
  const [manualTarget, setManualTarget] = React.useState<{ index: number; value: string }>();
  const manualInput = React.useRef<HTMLInputElement>(null);
  const manualIndex = manualTarget?.index;
  React.useEffect(() => {
    if (manualIndex !== undefined) manualInput.current?.focus();
  }, [manualIndex]);
  const mappingRef = React.useRef(mapping);
  const changeMapping = (next: ConfigSyncModelMapping, persist = true) => {
    mappingRef.current = next;
    setMapping(next);
    if (persist) save({ modelMapping: next });
  };
  const updateRule = (index: number, patch: Partial<ConfigSyncModelRule>, persist = true) => {
    const current = mappingRef.current;
    changeMapping({ ...current, rules: current.rules.map((rule, i) => i === index ? { ...rule, ...patch } : rule) }, persist);
  };
  const targetItems = React.useMemo(() => {
    const entries = catalog && catalog.providerId === providerId ? catalog.entries : [];
    const ids = selectableModelIds(codexModelCatalog(entries, provider?.codexModel));
    return [...ids.filter(id => id && id !== 'inherit').map(id => ({ id, label: id })), { id: '', label: '手动输入' }];
  }, [catalog, providerId, provider?.codexModel]);

  return <SidePanel open={open} size="wide" bodyClassName="sync-settings-body" title="同步设置" closeLabel="关闭同步设置"
    status={<SaveStatus state={status.state} onRetry={() => save({})} />}
    onOpenChange={next => {
      if (next) {
        mappingRef.current = saved;
        setMapping(saved);
        setManualTarget(undefined);
      }
      setOpen(next);
    }}
    trigger={<SidePanelTrigger render={<Button variant="ghost" size="icon" type="button" className="target-toggle sync-settings-trigger" disabled={disabled || !config} aria-label="同步设置" title="同步设置" />}>
      <Settings2 aria-hidden="true" />
    </SidePanelTrigger>}>
          <section className="sync-settings-section">
            <div className="sync-settings-line">
              <h3>自动同步</h3>
              <Switch checked={config?.autoSync !== false} aria-label="自动同步" onCheckedChange={checked => save({ autoSync: checked })} />
            </div>
          </section>

          <section className="sync-settings-section">
            <div className="sync-settings-line">
              <h3>模型映射</h3>
              <Button variant="ghost" size="sm" type="button" className="sync-settings-reset" disabled={!config?.modelMapping}
                onClick={() => { setManualTarget(undefined); changeMapping(defaults, false); save({ modelMapping: undefined }); }}>恢复默认</Button>
            </div>
            <div className="sync-model-rules">
              {mapping.rules.map((rule, index) => {
                const target = rule.target === 'inherit' ? '' : rule.target;
                return <div className="sync-model-rule" key={index}>
                  <input type="text" className="txt-input" value={rule.source} placeholder="claude-*" aria-label={`源模型 ${index + 1}`}
                    onChange={event => updateRule(index, { source: event.target.value }, false)}
                    onBlur={() => save({ modelMapping: mappingRef.current })} />
                  <span aria-hidden="true">→</span>
                  <ChoiceSelect label={`目标模型 ${index + 1}`} value={target || null} items={targetItems}
                    placeholder="选择目标模型" selectedLabel={target || undefined}
                    onChange={next => {
                      if (!next) {
                        setManualTarget({ index, value: target });
                        if (manualIndex === index) manualInput.current?.focus();
                        return;
                      }
                      setManualTarget(undefined);
                      updateRule(index, { target: next });
                    }} />
                  <Button variant="ghost" size="icon" type="button" aria-label={`删除规则 ${index + 1}`}
                    onClick={() => {
                      setManualTarget(undefined);
                      changeMapping({ ...mappingRef.current, rules: mappingRef.current.rules.filter((_, i) => i !== index) });
                    }}><Trash2 aria-hidden="true" /></Button>
                  {manualTarget?.index === index ? <InputPrimitive ref={manualInput} type="text"
                    className="txt-input sync-manual-target" placeholder="输入模型 ID" aria-label={`手动输入目标模型 ${index + 1}`}
                    autoComplete="off" spellCheck={false} value={manualTarget.value}
                    onChange={event => setManualTarget({ index, value: event.target.value })}
                    onBlur={event => {
                      const value = event.currentTarget.value.trim();
                      if (value && value !== target) updateRule(index, { target: value });
                      setManualTarget({ index, value: value || target });
                    }}
                    onKeyDown={event => {
                      if (event.key === 'Enter' && !event.nativeEvent.isComposing) event.currentTarget.blur();
                    }} /> : null}
                </div>;
              })}
            </div>
            <div className="sync-settings-actions">
              <Button variant="ghost" size="sm" type="button"
                onClick={() => changeMapping({ ...mappingRef.current, rules: [...mappingRef.current.rules, { source: '', target: '' }] }, false)}><Plus size={14} aria-hidden="true" /><span>添加规则</span></Button>
            </div>
          </section>

          <section className="sync-settings-section">
            <h3>默认推理档位</h3>
            <SegmentedControl label="默认推理档位" value={mapping.defaultReasoningEffort}
              onValueChange={value => changeMapping({ ...mappingRef.current, defaultReasoningEffort: value })}
              options={EFFORTS.map(value => ({ value, label: value }))} />
          </section>
  </SidePanel>;
}
