import * as React from 'react';
import { ArrowRight, CircleHelp, CircleMinus, Pencil, Plus, Settings2 } from 'lucide-react';
import { Popover } from '@base-ui/react/popover';
import { SaveStatus, SidePanel, SidePanelTrigger, useSaveStatus } from '@/components/ui/side-panel';
import { Button } from '@/components/ui/button';
import { HoverTip } from '@/components/ui/help-label';
import { Combobox, ComboboxInput, ComboboxItem, ComboboxList, ComboboxPopup } from '@/components/ui/combobox';
import { Switch } from '@/components/ui/switch';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { useBridge } from '@/bridge/store';
import type { ModelCatalogEntry } from '@/bridge/types';
import { codexModelCatalog, selectableModelIds } from '@/features/models/ModelPicker';
import { showErrorToast } from '@/lib/toast';
import { OFFICIAL_MODEL_REGISTRY } from '../../../shared/official-model-registry';
import type { ConfigSyncModelMapping, ConfigSyncModelRule, ConfigSyncProfilesConfig, ConfigSyncReasoningEffort } from '../types';

const EFFORTS: readonly ConfigSyncReasoningEffort[] = ['low', 'medium', 'high', 'xhigh', 'max'];
const EMPTY_RULES: readonly ConfigSyncModelRule[] = [];
const FALLBACK: ConfigSyncModelMapping = { defaultReasoningEffort: 'high', rules: [] };
type MappingClient = 'claude' | 'codex' | 'kiro';

/** Common fallback model IDs per client so suggestions remain useful when catalogs are empty. */
const COMMON_TARGET_MODELS: Readonly<Record<MappingClient, readonly string[]>> = {
  claude: ['opus', 'sonnet', 'haiku', 'claude-opus-5-5', 'claude-sonnet-5-5', 'claude-haiku-5-5'],
  codex: ['gpt-6.1-sol', 'gpt-6.1-terra', 'gpt-6-luna'],
  kiro: ['claude-opus-5.5', 'claude-sonnet-5.5', 'claude-haiku-5.5'],
};
const OFFICIAL_MODEL_IDS: readonly string[] = OFFICIAL_MODEL_REGISTRY.map(record => record.modelId);

export type SyncSettingsPatch = Pick<ConfigSyncProfilesConfig, 'autoSync' | 'claudeModelMapping' | 'modelMapping' | 'kiroModelMapping'>;

function uniqueModels(groups: readonly (readonly string[])[]): string[] {
  const seen = new Set<string>();
  const result: string[] = [];
  for (const group of groups) {
    for (const raw of group) {
      const id = raw.trim();
      if (!id || id === 'inherit' || seen.has(id)) continue;
      seen.add(id);
      result.push(id);
    }
  }
  return result;
}

function ModelTargetCombobox({ label, value, items, onCommit }: {
  label: string;
  value: string;
  items: readonly string[];
  onCommit: (next: string) => void;
}): React.ReactElement {
  const [text, setText] = React.useState(value);
  const [open, setOpen] = React.useState(false);
  const [searching, setSearching] = React.useState(false);
  const [customEntry, setCustomEntry] = React.useState(false);
  const inputRef = React.useRef<HTMLInputElement>(null);
  const textRef = React.useRef(text);
  textRef.current = text;
  React.useEffect(() => {
    setText(value);
    setSearching(false);
    setCustomEntry(false);
  }, [value]);

  const trimmed = text.trim();
  const query = trimmed.toLowerCase();
  const matched = React.useMemo(() => {
    if (!searching || !query) return [...items];
    return items.filter(item => item.toLowerCase().includes(query));
  }, [items, searching, query]);
  const hasExact = items.some(item => item.toLowerCase() === query);
  const createValue = searching && trimmed && !hasExact ? trimmed : null;

  const commit = React.useCallback((raw: string) => {
    const next = raw.trim();
    setSearching(false);
    setCustomEntry(false);
    if (!next) {
      setText(value);
      return;
    }
    setText(next);
    if (next !== value) onCommit(next);
  }, [onCommit, value]);

  const beginCustomEntry = () => {
    setText('');
    setSearching(true);
    setCustomEntry(true);
    setOpen(true);
    requestAnimationFrame(() => inputRef.current?.focus());
  };

  return (
    <div className="xwx-combobox sync-model-combobox">
      <Combobox
        items={matched}
        filteredItems={matched}
        filter={null}
        open={open}
        onOpenChange={nextOpen => {
          setOpen(nextOpen);
          if (!nextOpen) {
            setSearching(false);
            setCustomEntry(false);
            if (!textRef.current.trim()) setText(value);
          }
        }}
        value={items.includes(value) ? value : null}
        inputValue={text}
        onInputValueChange={(next, details) => {
          if (details.reason === 'item-press') return;
          setText(next);
          setSearching(true);
          if (!open) setOpen(true);
        }}
        onValueChange={next => {
          if (typeof next === 'string' && next.trim()) {
            setText(next);
            setSearching(false);
            setCustomEntry(false);
            setOpen(false);
            if (next !== value) onCommit(next);
          }
        }}
      >
        <ComboboxInput
          ref={inputRef}
          aria-label={label}
          placeholder={customEntry ? '输入自定义模型 ID，按 Enter 确认' : '选择或搜索、输入模型 ID'}
          autoComplete="off"
          spellCheck={false}
          onBlur={() => commit(textRef.current)}
          onKeyDown={event => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              event.preventDefault();
              setOpen(false);
              commit(textRef.current);
            }
          }}
        />
        <ComboboxPopup className="xwx-combobox-popup sync-model-popup">
          {matched.length > 0 ? (
            <ComboboxList>
              {(item: string) => (
                <ComboboxItem key={item} value={item} className="xwx-combobox-item">
                  <span className="model-option-id">{item}</span>
                </ComboboxItem>
              )}
            </ComboboxList>
          ) : (
            <div className="xwx-choice-empty">
              {createValue ? '列表中无此模型' : '暂无可用模型'}
            </div>
          )}
          <div className="xwx-choice-footer">
            {createValue ? (
              <button
                type="button"
                className="xwx-choice-footer-action"
                data-sync-model-action="create-custom"
                onMouseDown={event => event.preventDefault()}
                onClick={() => {
                  setOpen(false);
                  commit(createValue);
                }}
              >
                <span className="xwx-choice-footer-icon" aria-hidden="true"><Plus size={14} /></span>
                <span className="xwx-choice-footer-label">
                  添加「<span className="mono">{createValue}</span>」
                </span>
              </button>
            ) : (
              <button
                type="button"
                className="xwx-choice-footer-action"
                data-sync-model-action="enter-custom"
                onMouseDown={event => event.preventDefault()}
                onClick={beginCustomEntry}
              >
                <span className="xwx-choice-footer-icon" aria-hidden="true"><Plus size={14} /></span>
                <span className="xwx-choice-footer-label">添加自定义模型</span>
              </button>
            )}
          </div>
        </ComboboxPopup>
      </Combobox>
    </div>
  );
}

/** Edits global sync settings. Every change is saved at once; defaults stay implicit until edited. */
export function SyncSettingsSheet({ config, disabled, onSave }: {
  config: ConfigSyncProfilesConfig | null;
  disabled: boolean;
  onSave: (patch: SyncSettingsPatch) => Promise<boolean>;
}): React.ReactElement {
  const status = useSaveStatus();
  const save = (patch: SyncSettingsPatch) => { void status.track(onSave(patch)); };
  const claudeDefaults = config?.defaultClaudeModelMapping ?? EMPTY_RULES;
  const claudeSaved = config?.claudeModelMapping ?? claudeDefaults;
  const defaults = config?.defaultModelMapping ?? FALLBACK;
  const saved = config?.modelMapping ?? defaults;
  const kiroDefaults = config?.defaultKiroModelMapping ?? EMPTY_RULES;
  const kiroSaved = config?.kiroModelMapping ?? kiroDefaults;
  const [open, setOpen] = React.useState(false);
  const [mappingClient, setMappingClient] = React.useState<MappingClient>('codex');
  const [editingRules, setEditingRules] = React.useState(false);
  const rulesListRef = React.useRef<HTMLDivElement>(null);
  const pendingFocusIndexRef = React.useRef<number | null>(null);
  const { api, providers } = useBridge();
  const connections = React.useMemo(() => {
    const list = providers?.connections ?? [];
    const activeIds = new Set([providers?.active.codex, providers?.active.claude].filter(Boolean));
    return [...list].sort((a, b) => {
      const aScore = activeIds.has(a.id) ? 2 : 0;
      const bScore = activeIds.has(b.id) ? 2 : 0;
      return bScore - aScore;
    });
  }, [providers]);
  const connectionSignature = connections.map(p => `${p.id}:${p.adapter}:${p.baseUrl}:${p.bearerToken ? '1' : '0'}`).join('|');
  const [catalogByProvider, setCatalogByProvider] = React.useState<Readonly<Record<string, readonly ModelCatalogEntry[]>>>({});
  const [retry, retryCatalog] = React.useReducer(n => n + 1, 0);
  React.useEffect(() => {
    if (!open || connections.length === 0) return;
    let current = true;
    const load = async () => {
      let lastError: unknown;
      let anySuccess = false;
      for (const refresh of [false, true]) {
        await Promise.all(connections.map(async connection => {
          try {
            const entries = await api.fetchProviderModels({ providerId: connection.id, refresh });
            if (!current) return;
            anySuccess = true;
            setCatalogByProvider(prev => ({ ...prev, [connection.id]: entries }));
          } catch (error) {
            lastError = error;
          }
        }));
        if (!current) return;
      }
      if (current && !anySuccess && lastError) {
        showErrorToast('无法读取服务模型列表', lastError, 'sync-provider-models', {
          actionProps: { children: '重试', onClick: retryCatalog }
        });
      }
    };
    void load();
    return () => { current = false; };
  }, [api, open, connectionSignature, retry]);

  const [claudeRules, setClaudeRules] = React.useState<readonly ConfigSyncModelRule[]>(claudeSaved);
  const [mapping, setMapping] = React.useState<ConfigSyncModelMapping>(saved);
  const [kiroRules, setKiroRules] = React.useState<readonly ConfigSyncModelRule[]>(kiroSaved);
  const claudeRulesRef = React.useRef(claudeRules);
  const mappingRef = React.useRef(mapping);
  const kiroRulesRef = React.useRef(kiroRules);
  const sourceDirtyRef = React.useRef<Record<MappingClient, boolean>>({ claude: false, codex: false, kiro: false });
  const lastDefaultsRef = React.useRef({ claude: claudeDefaults, codex: defaults, kiro: kiroDefaults });

  React.useEffect(() => {
    if (!open) return;
    if (lastDefaultsRef.current.claude !== claudeDefaults) {
      lastDefaultsRef.current.claude = claudeDefaults;
      if (!config?.claudeModelMapping && !sourceDirtyRef.current.claude) {
        claudeRulesRef.current = claudeDefaults;
        setClaudeRules(claudeDefaults);
      }
    }
    if (lastDefaultsRef.current.codex !== defaults) {
      lastDefaultsRef.current.codex = defaults;
      if (!config?.modelMapping && !sourceDirtyRef.current.codex) {
        mappingRef.current = defaults;
        setMapping(defaults);
      }
    }
    if (lastDefaultsRef.current.kiro !== kiroDefaults) {
      lastDefaultsRef.current.kiro = kiroDefaults;
      if (!config?.kiroModelMapping && !sourceDirtyRef.current.kiro) {
        kiroRulesRef.current = kiroDefaults;
        setKiroRules(kiroDefaults);
      }
    }
  }, [open, config?.claudeModelMapping, claudeDefaults, config?.modelMapping, defaults, config?.kiroModelMapping, kiroDefaults]);

  const changeClaudeRules = (next: readonly ConfigSyncModelRule[], persist = true) => {
    claudeRulesRef.current = next;
    setClaudeRules(next);
    if (persist) save({ claudeModelMapping: next });
  };
  const changeMapping = (next: ConfigSyncModelMapping, persist = true) => {
    mappingRef.current = next;
    setMapping(next);
    if (persist) save({ modelMapping: next });
  };
  const changeKiroRules = (next: readonly ConfigSyncModelRule[], persist = true) => {
    kiroRulesRef.current = next;
    setKiroRules(next);
    if (persist) save({ kiroModelMapping: next });
  };
  const updateRule = (index: number, patch: Partial<ConfigSyncModelRule>, persist = true) => {
    if (mappingClient === 'claude') {
      const current = claudeRulesRef.current;
      changeClaudeRules(current.map((rule, i) => i === index ? { ...rule, ...patch } : rule), persist);
      return;
    }
    if (mappingClient === 'kiro') {
      const current = kiroRulesRef.current;
      changeKiroRules(current.map((rule, i) => i === index ? { ...rule, ...patch } : rule), persist);
      return;
    }
    const current = mappingRef.current;
    changeMapping({ ...current, rules: current.rules.map((rule, i) => i === index ? { ...rule, ...patch } : rule) }, persist);
  };

  const liveEntries = React.useMemo(() => {
    const merged = new Map<string, ModelCatalogEntry>();
    for (const connection of connections) {
      for (const entry of catalogByProvider[connection.id] ?? []) {
        if (!merged.has(entry.id)) merged.set(entry.id, entry);
      }
    }
    return [...merged.values()];
  }, [connections, catalogByProvider]);
  const configuredModelIds = React.useMemo(() => uniqueModels([
    connections.flatMap(connection => [
      ...Object.values(connection.claudeModels ?? {}).filter((id): id is string => typeof id === 'string'),
      connection.codexModel ?? '',
    ]),
  ]), [connections]);
  const allLiveIds = React.useMemo(() => selectableModelIds(liveEntries), [liveEntries]);
  const claudeTargetItems = React.useMemo(() => {
    const claudeLive = selectableModelIds(
      liveEntries.filter(model => !Array.isArray(model.clients) || model.clients.includes('claude')),
    );
    return uniqueModels([
      COMMON_TARGET_MODELS.claude,
      claudeLive,
      allLiveIds,
      OFFICIAL_MODEL_IDS,
      configuredModelIds,
      claudeRules.map(rule => rule.target),
    ]);
  }, [liveEntries, allLiveIds, configuredModelIds, claudeRules]);
  const codexTargetItems = React.useMemo(() => {
    const codexLive = selectableModelIds(codexModelCatalog(liveEntries));
    return uniqueModels([
      codexLive,
      COMMON_TARGET_MODELS.codex,
      allLiveIds,
      OFFICIAL_MODEL_IDS,
      configuredModelIds,
      mapping.rules.map(rule => rule.target),
    ]);
  }, [liveEntries, allLiveIds, configuredModelIds, mapping.rules]);
  const kiroTargetItems = React.useMemo(() => uniqueModels([
    COMMON_TARGET_MODELS.kiro,
    kiroDefaults.map(rule => rule.target),
    allLiveIds,
    OFFICIAL_MODEL_IDS,
    configuredModelIds,
    kiroRules.map(rule => rule.target),
  ]), [kiroDefaults, allLiveIds, configuredModelIds, kiroRules]);

  const activeRules = mappingClient === 'claude'
    ? claudeRules
    : mappingClient === 'kiro'
      ? kiroRules
      : mapping.rules;
  const activeTargetItems = mappingClient === 'claude'
    ? claudeTargetItems
    : mappingClient === 'kiro'
      ? kiroTargetItems
      : codexTargetItems;
  const canResetMapping = mappingClient === 'claude'
    ? Boolean(config?.claudeModelMapping)
    : mappingClient === 'kiro'
      ? Boolean(config?.kiroModelMapping)
      : Boolean(config?.modelMapping);

  React.useEffect(() => {
    const focusIdx = pendingFocusIndexRef.current;
    if (!editingRules || focusIdx === null) return;
    pendingFocusIndexRef.current = null;
    const input = rulesListRef.current?.querySelector<HTMLInputElement>(`input[data-sync-source-index="${focusIdx}"]`);
    if (input) {
      input.focus();
      if (input.value) input.select();
    }
  }, [editingRules, mappingClient, activeRules.length]);

  const flushDirtySource = () => {
    if (!sourceDirtyRef.current[mappingClient]) return;
    sourceDirtyRef.current[mappingClient] = false;
    if (mappingClient === 'claude') save({ claudeModelMapping: claudeRulesRef.current });
    else if (mappingClient === 'kiro') save({ kiroModelMapping: kiroRulesRef.current });
    else save({ modelMapping: mappingRef.current });
  };

  const finishEditing = () => {
    flushDirtySource();
    setEditingRules(false);
  };

  return <SidePanel open={open} size="wide" bodyClassName="sync-settings-body" title="同步设置" closeLabel="关闭同步设置"
    status={<SaveStatus state={status.state} onRetry={() => save({})} />}
    onOpenChange={next => {
      if (next) {
        sourceDirtyRef.current = { claude: false, codex: false, kiro: false };
        lastDefaultsRef.current = { claude: claudeDefaults, codex: defaults, kiro: kiroDefaults };
        claudeRulesRef.current = claudeSaved;
        setClaudeRules(claudeSaved);
        mappingRef.current = saved;
        setMapping(saved);
        kiroRulesRef.current = kiroSaved;
        setKiroRules(kiroSaved);
      } else {
        flushDirtySource();
      }
      pendingFocusIndexRef.current = null;
      setEditingRules(false);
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
              <div className="sync-settings-title">
                <h3>模型映射</h3>
                <Popover.Root>
                  <HoverTip content="模型映射说明">
                    <Popover.Trigger
                      type="button"
                      className="configuration-close sync-notes-trigger"
                      aria-label="模型映射说明"
                    >
                      <CircleHelp size={15} aria-hidden="true" />
                    </Popover.Trigger>
                  </HoverTip>
                  <Popover.Portal>
                    <Popover.Positioner className="conversation-header-menu-positioner" side="bottom" align="start" sideOffset={8} collisionPadding={12}>
                      <Popover.Popup className="sync-notes-popover sync-mapping-help-popover">
                        <div className="sync-explanation">
                          <h3>模型映射说明</h3>
                          <p className="sync-note-intro">此处仅列出支持在 Agent 配置中指定模型的客户端。Antigravity 的子代理格式不支持指定模型，始终使用当前会话模型。</p>
                          <p className="sync-note-intro">未匹配规则或留空时，目标客户端继承默认模型；下拉列表包含常见模型，也可直接输入自定义模型 ID。</p>
                        </div>
                      </Popover.Popup>
                    </Popover.Positioner>
                  </Popover.Portal>
                </Popover.Root>
              </div>
              <div className="sync-settings-head-actions">
                {editingRules ? (
                  <>
                    {canResetMapping && (
                      <Button variant="ghost" size="sm" type="button" className="sync-settings-reset"
                        onClick={() => {
                          sourceDirtyRef.current[mappingClient] = false;
                          if (mappingClient === 'claude') {
                            changeClaudeRules(claudeDefaults, false);
                            save({ claudeModelMapping: undefined });
                          } else if (mappingClient === 'kiro') {
                            changeKiroRules(kiroDefaults, false);
                            save({ kiroModelMapping: undefined });
                          } else {
                            changeMapping(defaults, false);
                            save({ modelMapping: undefined });
                          }
                        }}>恢复默认</Button>
                    )}
                    <Button variant="ghost" size="sm" type="button" className="sync-settings-edit-toggle is-done"
                      onClick={finishEditing}><span>完成</span></Button>
                  </>
                ) : (
                  <Button variant="ghost" size="sm" type="button" className="sync-settings-edit-toggle"
                    onClick={() => setEditingRules(true)}>
                    <Pencil size={14} aria-hidden="true" />
                    <span>编辑</span>
                  </Button>
                )}
              </div>
            </div>
            <SegmentedControl label="模型映射目标" value={mappingClient}
              onValueChange={nextClient => {
                flushDirtySource();
                setMappingClient(nextClient);
              }}
              options={[
                { value: 'claude', label: 'Claude' },
                { value: 'codex', label: 'ChatGPT' },
                { value: 'kiro', label: 'Kiro' },
              ]} />
            {activeRules.length === 0 ? (
              <p className="sync-model-empty">
                {mappingClient === 'claude'
                  ? '暂无自定义规则。原生 Claude Agent 保持原模型，其他来源继承默认模型。'
                  : '暂无映射规则，所有 Agent 将继承目标客户端默认模型。'}
              </p>
            ) : (
              <div className="sync-model-rules" ref={rulesListRef}>
                {activeRules.map((rule, index) => {
                  const target = rule.target === 'inherit' ? '' : rule.target;
                  return <div className="sync-model-rule" data-editing={editingRules ? 'true' : undefined} key={`${mappingClient}-${index}`}>
                    {editingRules ? (
                      <>
                        <Button variant="danger-ghost" size="icon" type="button" className="sync-model-remove"
                          aria-label={`删除规则 ${index + 1}`} title="删除规则"
                          onClick={() => {
                            if (mappingClient === 'claude') {
                              changeClaudeRules(claudeRulesRef.current.filter((_, i) => i !== index));
                            } else if (mappingClient === 'kiro') {
                              changeKiroRules(kiroRulesRef.current.filter((_, i) => i !== index));
                            } else {
                              changeMapping({ ...mappingRef.current, rules: mappingRef.current.rules.filter((_, i) => i !== index) });
                            }
                          }}><CircleMinus size={15} aria-hidden="true" /></Button>
                        <input type="text" className="txt-input" data-sync-source-index={index}
                          value={rule.source} placeholder="claude-*" aria-label={`源模型 ${index + 1}`}
                          onChange={event => {
                            sourceDirtyRef.current[mappingClient] = true;
                            updateRule(index, { source: event.target.value }, false);
                          }}
                          onBlur={flushDirtySource} />
                        <ArrowRight size={13} strokeWidth={1.75} className="sync-model-arrow" aria-hidden="true" />
                        <ModelTargetCombobox
                          label={`目标模型 ${index + 1}`}
                          value={target}
                          items={activeTargetItems}
                          onCommit={next => updateRule(index, { target: next })}
                        />
                      </>
                    ) : (
                      <>
                        <span
                          className={`sync-model-source${rule.source ? ' mono' : ' sync-model-source-empty'}`}
                          title={rule.source || undefined}
                        >
                          {rule.source || '未填写源模型'}
                        </span>
                        <ArrowRight size={13} strokeWidth={1.75} className="sync-model-arrow" aria-hidden="true" />
                        <span
                          className={`sync-model-target${target ? ' mono' : ' sync-model-target-empty'}`}
                          title={target || undefined}
                        >
                          {target || '继承默认模型'}
                        </span>
                      </>
                    )}
                  </div>;
                })}
              </div>
            )}
            {editingRules && (
              <div className="sync-settings-actions" data-indented={activeRules.length > 0 ? 'true' : undefined}>
                <Button variant="ghost" size="sm" type="button" className="inline-add-slot"
                  onClick={() => {
                    pendingFocusIndexRef.current = activeRules.length;
                    if (mappingClient === 'claude') changeClaudeRules([...claudeRulesRef.current, { source: '', target: '' }], false);
                    else if (mappingClient === 'kiro') changeKiroRules([...kiroRulesRef.current, { source: '', target: '' }], false);
                    else changeMapping({ ...mappingRef.current, rules: [...mappingRef.current.rules, { source: '', target: '' }] }, false);
                  }}><span>添加规则</span></Button>
              </div>
            )}
          </section>

          {mappingClient === 'codex' ? <section className="sync-settings-section">
            <h3>默认推理档位</h3>
            <SegmentedControl label="默认推理档位" value={mapping.defaultReasoningEffort}
              onValueChange={value => changeMapping({ ...mappingRef.current, defaultReasoningEffort: value })}
              options={EFFORTS.map(value => ({ value, label: value }))} />
          </section> : null}
  </SidePanel>;
}
