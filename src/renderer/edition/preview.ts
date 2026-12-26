import defaultClaudeModelMappingJson from '../../../src-native/src/edition/tools/sync-claude-model-mapping.json';
import defaultModelMappingJson from '../../../src-native/src/edition/tools/sync-model-mapping.json';
import defaultKiroModelMappingJson from '../../../src-native/src/edition/tools/sync-kiro-model-mapping.json';
import type { XwXDeckApi, ConfigSyncPreview, ConfigSyncPreviewEntry, ConfigSyncProfilesConfig, ExcelMarkdownBatchProgress, ExcelMarkdownResult, FeishuExportConfig, FeishuExportProgress, HeroSmsConfig } from '../bridge/types';
export function createEditionPreviewApi(previewQuery:URLSearchParams|undefined,_getApi:()=>XwXDeckApi):import('./types').EditionApi {
const scenario=previewQuery?.get('scenario');
const largeLists = scenario === 'large-lists';
let largeSyncPending = true;
let syncProgress: import('./types').ConfigSyncProgress | null = null;
const hasSyncBlocked = previewQuery?.get('sync-blocked') === '1' || scenario === 'sync-conflict';
const hasSyncNotes = previewQuery?.get('sync-notes') === '1';
const hasSyncCleanup = previewQuery?.get('sync-cleanup') === '1';
const hasSlowSync = previewQuery?.get('slow-sync') === '1';
const waitForSync = async (): Promise<void> => {
    if (!hasSlowSync) return;
    await new Promise<void>(resolve => window.setTimeout(resolve, 500));
  };
let browserSafeSyncPending = hasSyncBlocked;
let browserConflictSamples = hasSyncBlocked;
let browserResolvableConflictPending = hasSyncBlocked;
const syncedDefaultPaths = new Set<string>();
const excelListeners = new Set<(progress: ExcelMarkdownBatchProgress) => void>();
const canceledExcelJobs = new Set<string>();
const excelPreviewOutputs = new Map<string, string>();
const defaultClaudeModelMapping = defaultClaudeModelMappingJson as readonly import('./types').ConfigSyncModelRule[];
const defaultModelMapping = defaultModelMappingJson as import('./types').ConfigSyncModelMapping;
const defaultKiroModelMapping = defaultKiroModelMappingJson as readonly import('./types').ConfigSyncModelRule[];
const feishuListeners = new Set<(event: FeishuExportProgress) => void>();
let feishuConfig: FeishuExportConfig = {
  version: 3,
  appId: '',
  appSecret: '',
  outputDir: 'C:\\Projects\\Example\\MarkdownExport',
  maxDepth: 3,
  includeWikiChildren: true,
  compactSheet: true,
  compactWhiteboard: true,
  vlmMode: 'none',
};
let heroSmsConfig: HeroSmsConfig = {
  configured: false,
  apiKey: '',
  baseUrl: '',
  defaultBaseUrl: 'https://hero-sms.com/stubs/handler_api.php',
  defaultMaxPrice: null,
  recentServices: [],
};
let sync: ConfigSyncProfilesConfig = {
    version: 5,
    activeProfileId: 'browser-preview',
    profiles: [{
      id: 'browser-preview',
      name: '示例项目',
      sources: ['C:\\Projects\\Example\\AICodingConfig'],
      target: 'C:\\Projects\\Example',
      targets: { claude: true, codex: true, antigravity: false }
    }]
  };
if (largeLists) sync = {
  version: 5, activeProfileId: 'library-001',
  profiles: Array.from({ length: 200 }, (_, index) => ({
    id: `library-${String(index + 1).padStart(3, '0')}`,
    name: index === 0 ? '主项目' : `项目库 ${String(index + 1).padStart(3, '0')}${index % 7 === 0 ? '（多团队共享配置与客户端工具集合）' : ''}`,
    sources: Array.from({ length: 20 }, (_, source) => `D:/Projects/Library-${index + 1}/Team-${source + 1}/Client/AICodingConfig`),
    target: `D:/Projects/Library-${index + 1}/Client`, targets: { claude: true, codex: true, antigravity: false },
  })),
};
const buildPreview = (input: unknown): ConfigSyncPreview => {
    const cfg = (input && typeof input === 'object' && (input as ConfigSyncProfilesConfig).profiles)
      ? (input as ConfigSyncProfilesConfig)
      : sync;
    const requestedProfileId = input && typeof input === 'object' && typeof (input as { profileId?: unknown }).profileId === 'string'
      ? (input as { profileId: string }).profileId
      : cfg.activeProfileId;
    const profile = cfg.profiles?.find(p => p.id === requestedProfileId);
    const sourceSummaries = profile?.sources?.filter(Boolean).map((source, sourceIndex) => (
      sourceIndex === 0
        ? {
            sourceIndex,
            path: source,
            kind: 'mixed' as const,
            claude: { instructions: 1, skills: 4, agents: 2 },
            codex: { instructions: 1, skills: 3, agents: 2 },
            portable: { instructions: 0, skills: 2, agents: 0 }
          }
        : {
            sourceIndex,
            path: source,
            kind: 'portable' as const,
            claude: { instructions: 0, skills: 0, agents: 0 },
            codex: { instructions: 0, skills: 0, agents: 0 },
            portable: { instructions: 0, skills: 6, agents: 0 }
          }
    )) ?? [];
    if (largeLists && profile) {
      const entries: ConfigSyncPreviewEntry[] = Array.from({ length: 5000 }, (_, index): ConfigSyncPreviewEntry => ({
        kind: index % 40 === 0 ? 'blocked' : index % 2 === 0 ? 'add' : 'update', resource: 'skills',
        relativePath: `.agents/skills/team-${String(index + 1).padStart(5, '0')}/SKILL.md`,
        sourcePath: `${profile.sources[index % profile.sources.length]}/skills/team-${index + 1}/SKILL.md`,
        targetPath: `${profile.target}/.agents/skills/team-${index + 1}/SKILL.md`,
        ...(index % 40 === 0 ? { detail: '无法读取来源文件，请检查文件权限后重试。' } : {}),
      })).filter(entry => largeSyncPending || entry.kind === 'blocked');
      return { profileId: profile.id, add: largeSyncPending ? 2375 : 0, update: largeSyncPending ? 2500 : 0,
        remove: 0, adopt: 0, unchanged: largeSyncPending ? 0 : 4875, skipped: 0, blocked: 125,
        conflicts: 0, resolvable: 0, warnings: 0, entries, truncated: false, ready: true, sourceSummaries };
    }
    if (hasSyncNotes && profile?.sources?.length && profile.target?.trim()) {
      return {
        profileId: profile.id,
        add: 2,
        update: 0,
        remove: 0,
        adopt: 0,
        unchanged: 1199,
        skipped: 162,
        blocked: 0,
        conflicts: 0,
        resolvable: 0,
        warnings: 3,
        warningDetails: [{
          relativePath: '.agents/skills/compose-blueprint/SKILL.md',
          messages: [
            'Claude 参数占位符 $ARGUMENTS 已改写为显式 Codex 参数标记',
            '未知 frontmatter 字段 version 不属于 Agent Skills 标准字段，未复制'
          ]
        }, {
          relativePath: '.codex/agents/project-dev-review.toml',
          messages: [
            'MCP 服务名已作为依赖说明保留，没有自动修改 Codex MCP 配置。'
          ]
        }],
        entries: [{
          kind: 'add', resource: 'skills',
          relativePath: '.claude/skills/feishu-to-md/tools/feishu_to_markdown_v2.exe'
        }, {
          kind: 'add', resource: 'skills',
          relativePath: '.agents/skills/feishu-to-md/tools/feishu_to_markdown_v2.exe'
        }],
        truncated: false,
        ready: true,
        sourceSummaries
      };
    }
    if (hasSyncCleanup && profile?.target?.trim()) {
      const entries = [
        ...(!profile.targets.claude ? [
          { kind: 'remove' as const, resource: 'instructions', relativePath: 'CLAUDE.md', detail: '已关闭 Claude，移除 XwX Deck 受管文件' },
          { kind: 'remove' as const, resource: 'skills', relativePath: '.claude/skills/review/SKILL.md', detail: '已关闭 Claude，移除 XwX Deck 受管文件' }
        ] : []),
        ...(!profile.targets.codex && !profile.targets.antigravity ? [
          { kind: 'remove' as const, resource: 'instructions', relativePath: 'AGENTS.md', detail: '已关闭 ChatGPT 与 Antigravity，移除 XwX Deck 受管文件' },
          { kind: 'remove' as const, resource: 'skills', relativePath: '.agents/skills/review/SKILL.md', detail: '已关闭 ChatGPT 与 Antigravity，移除 XwX Deck 受管文件' }
        ] : []),
        ...(!profile.targets.antigravity ? [
          { kind: 'remove' as const, resource: 'agents', relativePath: '.agents/agents/reviewer.md', detail: '已关闭 Antigravity，移除 XwX Deck 受管文件' }
        ] : [])
      ];
      return {
        profileId: profile.id,
        add: 0,
        update: 0,
        remove: entries.length,
        adopt: 0,
        unchanged: 0,
        skipped: 0,
        blocked: 0,
        conflicts: 0,
        resolvable: 0,
        warnings: 0,
        entries,
        truncated: false,
        ready: true,
        message: entries.length > 0 ? undefined : '已是最新',
        sourceSummaries
      };
    }
    if (hasSyncBlocked && profile?.sources?.length && profile.target?.trim()) {
      const entries:ConfigSyncPreviewEntry[] = browserSafeSyncPending ? [
        {kind:'update',resource:'skills',relativePath:'.agents/skills/reviewer/SKILL.md'},
        {kind:'add',resource:'instructions',relativePath:'AGENTS.md'},
        {kind:'adopt',resource:'skills',relativePath:'.claude/skills/helper/SKILL.md'}
      ].map(entry=>({...entry,targetPath:profile.target+'/'+entry.relativePath})) as ConfigSyncPreviewEntry[] : [];
      if(browserResolvableConflictPending)entries.push({kind:'update',resource:'agents',relativePath:'.codex/agents/linked.toml',sourcePath:'F:/preview/source/linked.agent.md',targetPath:profile.target+'/.codex/agents/linked.toml',resolvable:true,detail:'先完整备份占位目录或链接，再写入源文件'});
      if(browserConflictSamples)entries.push({kind:'update',resource:'skills',relativePath:'.claude/skills/review/SKILL.md',targetPath:profile.target+'/.claude/skills/review/SKILL.md'});
      entries.push({kind:'blocked',resource:'agents',relativePath:'.codex/agents/broken.toml',sourcePath:'F:/preview/source/broken.agent.md',targetPath:profile.target+'/.codex/agents/broken.toml',reasonCode:'invalid-source',detail:'YAML frontmatter 无法解析，请打开源文件修正。'});
      return {profileId:profile.id,add:browserSafeSyncPending?1:0,update:(browserSafeSyncPending?1:0)+Number(browserResolvableConflictPending)+Number(browserConflictSamples),remove:0,adopt:browserSafeSyncPending?1:0,unchanged:197,skipped:0,blocked:1,conflicts:0,resolvable:Number(browserResolvableConflictPending),warnings:0,entries,truncated:false,ready:true,sourceSummaries};
    }
    if (profile?.sources?.filter(Boolean).length && profile.target?.trim()) {
      const targetRoot = profile.target.replace(/[\\/]+$/, '');
      const sourceRoot = profile.sources.find(Boolean)!.replace(/[\\/]+$/, '');
      const candidates: ConfigSyncPreviewEntry[] = [
        ...(profile.targets.claude ? [
          { kind: 'add' as const, resource: 'instructions', relativePath: 'CLAUDE.md', sourcePath: `${sourceRoot}/CLAUDE.md`, targetPath: `${targetRoot}/CLAUDE.md` },
          { kind: 'add' as const, resource: 'skills', relativePath: '.claude/skills/review/SKILL.md', sourcePath: `${sourceRoot}/skills/review/SKILL.md`, targetPath: `${targetRoot}/.claude/skills/review/SKILL.md` },
        ] : []),
        ...(profile.targets.codex || profile.targets.antigravity ? [
          { kind: 'add' as const, resource: 'instructions', relativePath: 'AGENTS.md', sourcePath: `${sourceRoot}/AGENTS.md`, targetPath: `${targetRoot}/AGENTS.md` },
          { kind: 'update' as const, resource: 'skills', relativePath: '.agents/skills/review/SKILL.md', sourcePath: `${sourceRoot}/skills/review/SKILL.md`, targetPath: `${targetRoot}/.agents/skills/review/SKILL.md` },
        ] : []),
        ...(profile.targets.codex ? [
          { kind: 'add' as const, resource: 'agents', relativePath: '.codex/agents/reviewer.toml', sourcePath: `${sourceRoot}/.claude/agents/reviewer.md`, targetPath: `${targetRoot}/.codex/agents/reviewer.toml` },
        ] : []),
        ...(profile.targets.antigravity ? [
          { kind: 'add' as const, resource: 'agents', relativePath: '.agents/agents/custom-research.md', sourcePath: `${sourceRoot}/.claude/agents/research.md`, targetPath: `${targetRoot}/.agents/agents/custom-research.md` },
        ] : []),
      ];
      const entries = candidates.filter(entry => !syncedDefaultPaths.has(`${profile.id}:${entry.relativePath}`));
      const add = entries.filter(entry => entry.kind === 'add').length;
      const update = entries.filter(entry => entry.kind === 'update').length;
      const warningDetails = [
        ...(profile.targets.codex ? [{
          relativePath: '.codex/agents/reviewer.toml',
          messages: ['MCP 服务名已作为依赖说明保留，没有自动修改 Codex MCP 配置。']
        }] : []),
        ...(profile.targets.antigravity ? [{
          relativePath: '.agents/agents/custom-research.md',
          messages: ['Agent 名称 research 与 Antigravity 内置子代理重名，目标已调整为 custom-research']
        }] : []),
      ];
      return {
        profileId: profile.id,
        add,
        update,
        remove: 0,
        adopt: 0,
        unchanged: candidates.length - entries.length,
        skipped: 0,
        blocked: 0,
        conflicts: 0,
        resolvable: 0,
        warnings: warningDetails.reduce((sum, item) => sum + item.messages.length, 0),
        warningDetails,
        entries,
        truncated: false,
        ready: true,
        sourceSummaries
      };
    }
    return {
      profileId: profile?.id ?? '',
      add: 0, update: 0, remove: 0, adopt: 0, unchanged: 0, skipped: 0, blocked: 0, conflicts: 0, resolvable: 0, warnings: 0,
      entries: [], truncated: false, ready: false,
      sourceSummaries,
      message: !profile?.sources?.length
        ? '选择源目录后显示差异'
        : '选择目标目录后显示差异'
    };
  };
const devicePreviewMode = previewQuery?.get('device-preview') || '';
let devicePreviewStep = devicePreviewMode === 'guide' || devicePreviewMode === 'loading' ? 'install_helper' : 'ready';
let devicePreviewStarted = devicePreviewMode !== 'loading';
const previewClientState: Record<string, 'linked' | 'none'> = {
  codex: 'linked',
  'claude-code': 'none',
  cursor: 'none',
  gemini: 'none',
};
const previewClientRows = () => [
  { id: 'codex', label: 'ChatGPT 与 Codex', icon: 'chatgpt', client: 'codex', found: true, settings: '~/.codex/config.toml', state: previewClientState.codex, note: '', hint: '新开会话后生效' },
  { id: 'claude-code', label: 'Claude Code', icon: 'claude', client: 'claude', found: true, settings: '~/.claude.json', state: previewClientState['claude-code'], note: '', hint: '新开会话后生效' },
  { id: 'cursor', label: 'Cursor', icon: 'cursor', client: 'cursor', found: true, settings: '~/.cursor/mcp.json', state: previewClientState.cursor, note: '', hint: '新开会话后生效' },
  { id: 'gemini', label: 'Gemini CLI', icon: 'gemini', client: 'gemini', found: false, settings: '~/.gemini/settings.json', state: previewClientState.gemini, note: '', hint: '新开会话后生效' },
];
const removedPreviewDevices = new Set<string>();
let wirelessAndroid: { id: string; platform: string; name: string; model: string; os: string; connection: string; endpoint: string; state: string; setup: string } | undefined;
// 预览用的二维码图形，只在打开扫码入口时生成一次，不进入正式界面。
let previewQr: string | undefined;
const previewQrImage = () => {
  if (previewQr) return previewQr;
  const finders: [number, number][] = [[0, 0], [22, 0], [0, 22]];
  let cells = '';
  for (let y = 0; y < 29; y += 1) {
    for (let x = 0; x < 29; x += 1) {
      const block = finders.find(([bx, by]) => x >= bx && x < bx + 7 && y >= by && y < by + 7);
      const on = block
        ? (() => {
            const rx = x - block[0];
            const ry = y - block[1];
            return rx === 0 || rx === 6 || ry === 0 || ry === 6 || (rx >= 2 && rx <= 4 && ry >= 2 && ry <= 4);
          })()
        : (x * 7 + y * 13 + ((x * y) % 5)) % 3 === 0;
      if (on) cells += `<rect x="${x + 4}" y="${y + 4}" width="1" height="1"/>`;
    }
  }
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="296" height="296" viewBox="0 0 37 37" shape-rendering="crispEdges"><rect width="37" height="37" fill="#fff"/><g fill="#111">${cells}</g></svg>`;
  previewQr = `data:image/svg+xml,${encodeURIComponent(svg)}`;
  return previewQr;
};
const wirelessPreviewResult = (endpoint: string) => {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  const device = { id: 'android:preview-pixel', platform: 'android', name: 'Pixel 9',
    model: 'Pixel 9', os: '16', connection: 'wifi', endpoint, state: 'online', setup: '' };
  wirelessAndroid = device;
  removedPreviewDevices.delete(device.id);
  return {
    id: device.id,
    devices: previewDevices(),
    relay: `${proto}//${window.location.host}/__device-preview-ws?k=preview`,
    mcp: { command: '/Applications/XwX Deck.app/Contents/MacOS/xwx-deck-native' },
  };
};
const previewDevices = () => {
  const base = [{
    id: 'preview-iphone-16',
    platform: 'ios',
    name: 'iPhone 16',
    model: 'iPhone 16',
    os: '18.6',
    connection: 'usb',
    state: devicePreviewStep === 'ready' ? 'online' : 'needs_setup',
    setup: devicePreviewStep === 'ready' ? '' : devicePreviewStep,
  }];
  if (devicePreviewMode === 'multi') {
    base.push({
      id: 'preview-ipad-pro',
      platform: 'ios',
      name: 'iPad Pro',
      model: 'iPad Pro',
      os: '18.6',
      connection: 'usb',
      state: 'online',
      setup: '',
    });
  }
  if (devicePreviewMode === 'hub' || devicePreviewMode === 'clients') {
    base[0].connection = 'wifi';
    base.push({ id: 'android:preview-galaxy', platform: 'android', name: 'Galaxy S24',
      model: 'SM-S9210', os: '15', connection: 'usb', state: 'online', setup: '' });
    if (!wirelessAndroid) base.push({ id: 'android:preview-pixel', platform: 'android', name: 'Pixel 9',
      model: 'Pixel 9', os: '16', connection: 'wifi', state: 'offline', setup: '' });
  }
  if (wirelessAndroid) base.push(wirelessAndroid);
  return base.filter(device => !removedPreviewDevices.has(device.id));
};
return {
getSyncConfig: async () => structuredClone({ ...sync, defaultClaudeModelMapping, defaultModelMapping, defaultKiroModelMapping, defaultModelMappingMeta: { source: 'bundled' as const } }),
onConfigSyncAuto: (_listener) => () => undefined,
saveSyncConfig: async (value) => { await waitForSync(); const { defaultClaudeModelMapping: _c, defaultModelMapping: _defaults, defaultKiroModelMapping: _k, defaultModelMappingMeta: _m, ...saved } = structuredClone(value as ConfigSyncProfilesConfig); sync = { ...saved }; return structuredClone({ ...sync, defaultClaudeModelMapping, defaultModelMapping, defaultKiroModelMapping, defaultModelMappingMeta: { source: 'bundled' as const } }); },
previewConfigSync: async (value) => {
      await waitForSync();
      if (scenario === 'sync-preview-failed') throw new Error('模拟来源目录无法读取');
      return buildPreview(value);
    },
previewConfigSyncDiff: async (payload) => {
      await waitForSync();
      return {
        relativePath: payload.relativePath,
        kind: payload.kind ?? 'update',
        sourceText: `# ${payload.relativePath}\n\n来自源目录的示例配置内容。\n`,
        targetText: payload.kind === 'add' ? null : `# ${payload.relativePath}\n\n目标目录中的旧配置内容。\n`,
        sourcePath: payload.sourcePath ?? null,
        targetPath: payload.targetPath ?? null,
        binary: false,
        truncated: false,
        identical: false,
      };
    },
getConfigSyncProgress: async () => syncProgress,
runConfigSync: async (value) => {
      await waitForSync();
      const input = value as { profileId?: string; progressId?: string };
      const planned = buildPreview(value).entries.filter(entry => entry.kind !== 'blocked');
      const progressEntries: Record<string, 'processing' | 'processed' | 'failed'> = {};
      const report = (completed: number) => {
        planned.forEach((entry, index) => {
          if (entry.targetPath && index <= completed) progressEntries[entry.targetPath] = index < completed ? 'processed' : 'processing';
        });
        syncProgress = { profileId: input.profileId ?? sync.activeProfileId, progressId: input.progressId ?? '', phase: 'writing', completed, total: planned.length, entries: { ...progressEntries } };
      };
      if (largeLists) {
        for (const completed of [0, 1000, 2000, 3000, 4000, 4875]) {
          report(completed);
          await new Promise(resolve => setTimeout(resolve, 150));
        }
        syncProgress = { ...syncProgress!, phase: 'done' };
        largeSyncPending = false;
        return { status: 'partial', completed: 4875, written: 4875, removed: 0, adopted: 0, failed: 0, issues: [], preview: buildPreview(value) };
      }
      if (hasSlowSync) {
        for (let completed = 0; completed <= planned.length; completed++) {
          report(completed);
          await new Promise(resolve => setTimeout(resolve, 400));
        }
        syncProgress = { ...syncProgress!, phase: 'checking' };
        await waitForSync();
      }
      const safe=browserSafeSyncPending?3:0;
      const forced=Number(browserResolvableConflictPending)+Number(browserConflictSamples);
      browserSafeSyncPending=false;
      browserResolvableConflictPending=false;
      browserConflictSamples=false;
      const defaultWritten = !hasSyncBlocked && !hasSyncNotes && !hasSyncCleanup ? planned.length : 0;
      if (defaultWritten > 0) {
        const activeId = input.profileId ?? sync.activeProfileId;
        for (const entry of planned) syncedDefaultPaths.add(`${activeId}:${entry.relativePath}`);
      }
      const preview = buildPreview(value);
      const issues = preview.entries
        .filter(entry => entry.kind === 'blocked')
        .map(entry => ({
          code: entry.reasonCode ?? 'invalid-source' as const,
          resource: entry.resource,
          relativePath: entry.relativePath,
          message: entry.detail ?? '该项暂未同步。',
          sourcePath: entry.sourcePath,
          targetPath: entry.targetPath
        }));
      const totalWritten = defaultWritten || (safe + forced);
      return {
        status: issues.length > 0 ? (totalWritten > 0 ? 'partial' as const : 'failed' as const) : 'completed' as const,
        written: totalWritten,
        removed: 0,
        adopted: 0,
        failed: issues.length,
        completed: totalWritten,
        issues,
        preview
      };
    },
openConfigSyncPath: async () => { await waitForSync(); },
discoverConfigSyncWorkspace: async () => {
      await waitForSync();
      return {
        workspaceRoot: 'C:\\Projects\\Example',
        clientRoot: 'C:\\Projects\\Example',
        primarySource: 'C:\\Projects\\Example\\AICodingConfig'
      };
    },
convertExcelToMarkdown: async () => ({ canceled: false, files: 1, succeeded: 1, failed: 0, results: [] }),
deviceConsole: async (action, data) => {
      if (!devicePreviewMode) throw new Error('请在桌面端使用真机调试');
      if (action === 'start' || action === 'restart') {
        if (devicePreviewMode === 'guide' || devicePreviewMode === 'loading') {
          await new Promise(resolve => window.setTimeout(resolve, devicePreviewMode === 'loading' ? 2400 : 700));
        }
        devicePreviewStarted = true;
        const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
        return {
          relay: `${proto}//${window.location.host}/__device-preview-ws?k=preview`,
          devices: previewDevices(),
          mcp: { command: '/Applications/XwX Deck.app/Contents/MacOS/xwx-deck' },
        };
      }
      if (action === 'usbDevices' || action === 'devices') return devicePreviewStarted ? previewDevices() : [];
      if (action === 'iosSetup') return devicePreviewStep;
      if (action === 'installHelper' || action === 'startHelper') {
        await new Promise(resolve => window.setTimeout(resolve, 450));
        devicePreviewStep = 'ready';
        return null;
      }
      if (action === 'iosAction' || action === 'androidAction') {
        await new Promise(resolve => window.setTimeout(resolve, 160));
        const d = data || {};
        const op = String(d.op || 'tap');
        const pt = (x: unknown, y: unknown) => ({ x: Math.round(Number(x || 0) * 393), y: Math.round(Number(y || 0) * 852) });
        if (op === 'tap' || op === 'hold' || op === 'swipe') {
          return {
            ok: true,
            action: {
              from: pt(d.x, d.y),
              ...(op === 'swipe' ? { to: pt(d.endX, d.endY) } : {}),
              durationMs: Math.round(Number(d.duration || 0.08) * 1000),
              screen: { unit: 'pt' },
            },
          };
        }
        return { ok: true, action: {} };
      }
      if (action === 'pairAndroid') {
        await new Promise(resolve => window.setTimeout(resolve, 300));
        const addr = String(data?.address || '').trim();
        const code = String(data?.code || '').trim();
        if (!addr.includes(':') || !/^\d{6}$/.test(code)) throw new Error('请填写有效的配对地址与 6 位配对码');
        return { host: addr.replace(/:[^:]*$/, '') };
      }
      if (action === 'connectAndroid') {
        await new Promise(resolve => window.setTimeout(resolve, 350));
        const addr = String(data?.address || '').trim();
        if (!addr.includes(':')) throw new Error('连接地址需包含端口号');
        return wirelessPreviewResult(addr);
      }
      if (action === 'pairAndroidQrStart') {
        await new Promise(resolve => window.setTimeout(resolve, 200));
        return { pairing: "preview-qr", image: previewQrImage() };
      }
      if (action === 'pairAndroidQrWait') {
        await new Promise(resolve => window.setTimeout(resolve, 1200));
        return wirelessPreviewResult('192.168.1.42:41567');
      }
      if (action === 'removeDevice') {
        const target = String(data?.device || '');
        removedPreviewDevices.add(target);
        return { devices: previewDevices() };
      }
      if (action === 'clientLinks') return previewClientRows();
      if (action === 'linkClient') {
        await new Promise(resolve => window.setTimeout(resolve, 180));
        const id = String(data?.client || '');
        if (id in previewClientState) previewClientState[id] = data?.linked ? 'linked' : 'none';
        return { hint: '新开会话后生效', clients: previewClientRows() };
      }
      if (action === 'clientTask') return null;
      if (action === 'saveShot') return true;
      return null;
    },
onDeviceConsole: () => () => undefined,
feishuExport: async (action, data) => {
      if (action === 'getConfig') return structuredClone(feishuConfig);
      if (action === 'saveConfig') {
        feishuConfig = { ...feishuConfig, ...(data as Partial<FeishuExportConfig>) };
        return structuredClone(feishuConfig);
      }
      if (action === 'getAuthStatus') {
        return {
          authorized: Boolean(feishuConfig.appId && feishuConfig.appSecret),
          canRefresh: false,
          userName: feishuConfig.appId ? '示例用户' : '',
          openId: '',
          appId: feishuConfig.appId,
          credentialSource: feishuConfig.appId ? 'custom' : 'unavailable',
          expiresAt: null,
          error: null,
          toolInstalled: true,
        };
      }
      if (action === 'clearAuth') {
        return {
          authorized: false,
          canRefresh: false,
          userName: '',
          openId: '',
          appId: feishuConfig.appId,
          credentialSource: 'custom',
          expiresAt: null,
          error: null,
          toolInstalled: true,
        };
      }
      if (action === 'chooseOutputDir') return feishuConfig.outputDir;
      if (action === 'diagnose') return { items: [] };
      if (action === 'cancelAuth' || action === 'cancelExport' || action === 'openOutput') return null;
      if (action === 'readOutput') return '# 飞书示例文档\n\n浏览器预览示例内容。';
      throw new Error('请在桌面端完成飞书授权与导出');
    },
onFeishuProgress: (listener: (event: FeishuExportProgress) => void) => {
      feishuListeners.add(listener);
      return () => { feishuListeners.delete(listener); };
    },
heroSms: async (action, data) => {
      if (action === 'getConfig') return structuredClone(heroSmsConfig);
      if (action === 'saveConfig') {
        const input = (data ?? {}) as Partial<HeroSmsConfig>;
        const apiKey = typeof input.apiKey === 'string' ? input.apiKey.trim() : heroSmsConfig.apiKey;
        const baseUrl = typeof input.baseUrl === 'string' ? input.baseUrl.trim() : heroSmsConfig.baseUrl;
        heroSmsConfig = { ...heroSmsConfig, configured: Boolean(apiKey), apiKey, baseUrl };
        return structuredClone(heroSmsConfig);
      }
      if (action === 'clearKey') {
        heroSmsConfig = { ...heroSmsConfig, configured: false, apiKey: '' };
        return structuredClone(heroSmsConfig);
      }
      if (action === 'getHistory' || action === 'clearHistory') return { items: [] };
      throw new Error('请在桌面端配置个人 HeroSMS API 密钥后使用');
    },
chooseExcelFiles: async () => ['C:\\Demo\\战斗数值表.xlsx', 'C:\\Demo\\界面文案.csv'],
getPathForFile: (file) => file?.name ?? '',
convertExcelFiles: async ({ jobId, paths, vlmEnabled, modelId }) => {
      canceledExcelJobs.delete(jobId);
      const emit = (fileIndex: number, filePath: string, event: ExcelMarkdownBatchProgress['event']) => {
        for (const listener of excelListeners) listener({ jobId, fileIndex, filePath, event });
      };
      const results: import('./types').ExcelMarkdownFileResult[] = [];
      let succeeded = 0;
      for (let index = 0; index < paths.length; index++) {
        const inputPath = paths[index]!;
        if (canceledExcelJobs.has(jobId)) break;
        const phases: ExcelMarkdownBatchProgress['event'][] = vlmEnabled
          ? [{ phase: 'parsing' }, { phase: 'extracting', imgTotal: 2 }, { phase: 'vlm', imgIndex: 1, imgTotal: 2 }, { phase: 'vlm', imgIndex: 2, imgTotal: 2 }, { phase: 'assembling' }, { phase: 'done' }]
          : [{ phase: 'parsing' }, { phase: 'extracting' }, { phase: 'assembling' }, { phase: 'done' }];
        for (const event of phases) {
          if (canceledExcelJobs.has(jobId)) break;
          emit(index, inputPath, event);
          await new Promise(resolve => setTimeout(resolve, 140));
        }
        if (canceledExcelJobs.has(jobId)) break;
        const outputPath = inputPath.replace(/\.(xlsx|csv)$/i, '.md');
        const baseName = inputPath.split(/[\\/]/).pop() || inputPath;
        excelPreviewOutputs.set(outputPath, [
          `# ${baseName}`,
          '',
          '> 浏览器预览生成的示例 Markdown，不读取或写入真实磁盘文件。',
          '',
          '| 编号 | 名称 | 数值 | 说明 |',
          '| --- | --- | ---: | --- |',
          '| 1001 | 角色基础攻击 | 120 | 示例配置行 |',
          '| 1002 | 暴击倍率 | 1.5 | 示例配置行 |',
          ...(vlmEnabled ? ['', `## 图片识别摘要（${modelId || '视觉模型'}）`, '', '- 示例图片 1：界面布局标注示意图。'] : []),
        ].join('\n'));
        succeeded += 1;
        results.push({ inputPath, outputPath, ok: true, sheets: 2, rows: 12, images: vlmEnabled ? 2 : 0 });
      }
      const canceled = canceledExcelJobs.has(jobId);
      canceledExcelJobs.delete(jobId);
      return { canceled, files: paths.length, succeeded, failed: 0, vlmEnabled, results } as ExcelMarkdownResult;
    },
cancelExcelConversion: async (jobId) => { canceledExcelJobs.add(jobId); },
openExcelOutput: async () => undefined,
readExcelOutput: async (filePath) => excelPreviewOutputs.get(filePath) ?? `# ${filePath}\n\n浏览器预览示例内容。`,
onExcelProgress: (listener: (progress: ExcelMarkdownBatchProgress) => void) => {
      excelListeners.add(listener);
      return () => { excelListeners.delete(listener); };
    },

};
}
