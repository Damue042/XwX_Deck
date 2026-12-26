export const OPEN_RELEASE_NOTES_EVENT = 'xwxdeck:open-release-notes';

export interface ReleaseNoteEntry {
  readonly version: string;
  readonly date?: string;
  readonly items: readonly string[];
}

export const BUNDLED_RELEASE_NOTES: readonly ReleaseNoteEntry[] = [
  {
    version: '1.4.1',
    date: '2026-12-18',
    items: [
      '升级 HeroSMS 接码档位选择与独立网页体验，优化文档导出与真机调试界面',
      '改进配置同步差异对比与目录链接能力，统一多客户端分发管理流程',
      '新增应用内更新日志面板，优化模型选择、Trace 导出脱敏与整体稳定性',
    ],
  },
  {
    version: '1.4.0',
    date: '2026-12-16',
    items: [
      '拆分内置工具与规则模块，支持独立热更新并保持离线可用',
      '优化模型切换、客户端接入指引与报错反馈体验，新增运行环境体检',
      '改进界面排版与多客户端兼容性，提升整体稳定性与响应速度',
    ],
  },
  {
    version: '1.3.7',
    date: '2026-12-14',
    items: [
      '新增 HarmonyOS 与旧版 iOS 真机调试，扩展多客户端接入与 Cherry Studio 导入',
      '优化 ChatGPT 官方账号启动与恢复流程，新增问题反馈和备份内容核对体验',
      '优化配置同步兼容性、模型目录、Trace 恢复提示与自动更新可靠性',
    ],
  },
  {
    version: '1.3.6',
    date: '2026-12-09',
    items: [
      '新增 Antigravity、MiniMax Code、ZCode 与 OpenChamber 客户端配置',
      '配置、客户端、API 服务与订阅列表在打开前完成排序',
      '修复 Windows 旧版 iOS 安装后停在“正在安装”',
    ],
  },
  {
    version: '1.3.5',
    date: '2026-12-09',
    items: [
      '升级真机调试外框适配与独立悬浮窗体验',
      '优化 Trace 会话搜索结果定位与 Kiro 用量展示',
      '升级全站字体排版与日夜多层阴影视觉质感',
    ],
  },
  {
    version: '1.3.0',
    date: '2026-12-03',
    items: [
      '新增 HeroSMS 虚拟号接码与租号',
      '优化真机调试的多尺寸适配与连接管理',
      '优化界面动效和整体交互体验',
    ],
  },
];

/** Clean raw release notes text from update manifests into plain bullet items. */
export function parseReleaseNoteItems(raw: string | undefined): string[] {
  if (!raw) return [];
  return raw
    .split(/\r?\n/)
    .map(line => line.trim().replace(/^[-*•]\s+/, '').trim())
    .filter(Boolean);
}

/** Normalize an ISO timestamp or date string into YYYY-MM-DD when possible. */
export function formatReleaseDate(raw: string | undefined): string | undefined {
  const trimmed = raw?.trim();
  if (!trimmed) return undefined;
  const isoDate = trimmed.match(/^(\d{4}-\d{2}-\d{2})/);
  if (isoDate) return isoDate[1];
  const parsed = Date.parse(trimmed);
  if (Number.isFinite(parsed)) {
    const date = new Date(parsed);
    const year = date.getUTCFullYear();
    const month = String(date.getUTCMonth() + 1).padStart(2, '0');
    const day = String(date.getUTCDate()).padStart(2, '0');
    return `${year}-${month}-${day}`;
  }
  return trimmed;
}

interface ParsedSemver {
  readonly major: number;
  readonly minor: number;
  readonly patch: number;
  readonly prerelease: readonly string[];
}

export function normalizeVersion(version: string | undefined): string {
  return (version ?? '').trim().replace(/^v/i, '');
}

function parseSemver(version: string | undefined): ParsedSemver | null {
  const normalized = normalizeVersion(version);
  const match = normalized.match(/^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/);
  if (!match) return null;
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3]);
  if (!Number.isSafeInteger(major) || !Number.isSafeInteger(minor) || !Number.isSafeInteger(patch)) return null;
  const prerelease = match[4] ? match[4].split('.').filter(Boolean) : [];
  return { major, minor, patch, prerelease };
}

export function isValidSemver(version: string | undefined): boolean {
  return parseSemver(version) !== null;
}

/** Compare two semantic versions. Returns > 0 if `a > b`, < 0 if `a < b`, 0 if equal or unparseable. */
export function compareSemver(a: string | undefined, b: string | undefined): number {
  const left = parseSemver(a);
  const right = parseSemver(b);
  if (!left || !right) return 0;
  if (left.major !== right.major) return left.major - right.major;
  if (left.minor !== right.minor) return left.minor - right.minor;
  if (left.patch !== right.patch) return left.patch - right.patch;
  const leftPre = left.prerelease;
  const rightPre = right.prerelease;
  if (leftPre.length === 0 && rightPre.length === 0) return 0;
  if (leftPre.length === 0) return 1;
  if (rightPre.length === 0) return -1;
  const len = Math.max(leftPre.length, rightPre.length);
  for (let i = 0; i < len; i++) {
    const l = leftPre[i];
    const r = rightPre[i];
    if (l === undefined) return -1;
    if (r === undefined) return 1;
    if (l === r) continue;
    const lNum = /^\d+$/.test(l) ? Number(l) : null;
    const rNum = /^\d+$/.test(r) ? Number(r) : null;
    if (lNum !== null && rNum !== null) return lNum - rNum;
    if (lNum !== null) return -1;
    if (rNum !== null) return 1;
    return l < r ? -1 : 1;
  }
  return 0;
}

export function isHigherSemver(candidate: string | undefined, baseline: string | undefined): boolean {
  if (!isValidSemver(candidate) || !isValidSemver(baseline)) return false;
  return compareSemver(candidate, baseline) > 0;
}
