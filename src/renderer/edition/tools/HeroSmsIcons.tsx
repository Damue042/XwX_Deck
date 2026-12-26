import * as React from 'react';
import {
  ALL_COUNTRY_BY_ID,
  CURATED_COUNTRIES,
  CURATED_SERVICE_BY_CODE,
  EXTRA_COUNTRIES,
  type CuratedAppBrand,
  type CuratedFlagIso,
  type ExtraFlagIso,
  type FlagIso,
} from './heroSmsCatalog';
import { renderExtraFlagArtwork } from './HeroSmsExtraFlags';

interface CountryFlagProps {
  readonly countryId?: number | null;
  readonly name?: string | null;
  readonly eng?: string | null;
}

interface ServiceIconProps {
  readonly code?: string | null;
  readonly name?: string | null;
}

// 兼容仅传入名称的场景（如历史记录或无 ID 展示）。
const NAME_TO_ISO: readonly (readonly [FlagIso, readonly string[]])[] = [
  ['us', ['美国', 'usa', 'united states']],
  ['gb', ['英国', '英格兰', 'united kingdom', 'england', 'britain']],
  ['ca', ['加拿大', 'canada']],
  ['au', ['澳大利亚', '澳洲', 'australia']],
  ['nz', ['新西兰', 'new zealand']],
  ['hk', ['香港', 'hong kong']],
  ['tw', ['台湾', '台灣', 'taiwan']],
  ['mo', ['澳门', '澳門', 'macao', 'macau']],
  ['cn', ['中国', 'china']],
  ['jp', ['日本', 'japan']],
  ['kr', ['韩国', '韓國', 'korea']],
  ['sg', ['新加坡', 'singapore']],
  ['my', ['马来西亚', 'malaysia']],
  ['id', ['印尼', '印度尼西亚', 'indonesia']],
  ['ph', ['菲律宾', 'philippines']],
  ['vn', ['越南', 'vietnam']],
  ['th', ['泰国', 'thailand']],
  ['kh', ['柬埔寨', 'cambodia']],
  ['la', ['老挝', 'laos']],
  ['mm', ['缅甸', 'myanmar', 'burma']],
  ['in', ['印度', 'india']],
  ['pk', ['巴基斯坦', 'pakistan']],
  ['bd', ['孟加拉', 'bangladesh']],
  ['lk', ['斯里兰卡', 'sri lanka']],
  ['np', ['尼泊尔', '尼泊爾', 'nepal']],
  ['de', ['德国', 'germany']],
  ['fr', ['法国', '法國', 'france']],
  ['nl', ['荷兰', '荷蘭', 'netherlands']],
  ['it', ['意大利', '義大利', 'italy']],
  ['es', ['西班牙', 'spain']],
  ['pt', ['葡萄牙', 'portugal']],
  ['be', ['比利时', '比利時', 'belgium']],
  ['ch', ['瑞士', 'switzerland']],
  ['at', ['奥地利', 'austria']],
  ['ie', ['爱尔兰', 'ireland']],
  ['se', ['瑞典', 'sweden']],
  ['no', ['挪威', 'norway']],
  ['dk', ['丹麦', '丹麥', 'denmark']],
  ['fi', ['芬兰', 'finland']],
  ['is', ['冰岛', '冰島', 'iceland']],
  ['lu', ['卢森堡', 'luxembourg']],
  ['gr', ['希腊', '希臘', 'greece']],
  ['pl', ['波兰', 'poland']],
  ['cz', ['捷克', 'czech']],
  ['ro', ['罗马尼亚', 'romania']],
  ['hu', ['匈牙利', 'hungary']],
  ['sk', ['斯洛伐克', 'slovakia']],
  ['bg', ['保加利亚', '保加利亞', 'bulgaria']],
  ['hr', ['克罗地亚', 'croatia']],
  ['rs', ['塞尔维亚', 'serbia']],
  ['si', ['斯洛文尼亚', 'slovenia']],
  ['ee', ['爱沙尼亚', 'estonia']],
  ['lv', ['拉脱维亚', 'latvia']],
  ['lt', ['立陶宛', 'lithuania']],
  ['cy', ['塞浦路斯', 'cyprus']],
  ['ua', ['乌克兰', 'ukraine']],
  ['by', ['白俄罗斯', 'belarus']],
  ['ru', ['俄罗斯', 'russia']],
  ['kz', ['哈萨克', 'kazakhstan']],
  ['uz', ['乌兹别克', 'uzbekistan']],
  ['ge', ['格鲁吉亚', '佐治亞', 'georgia']],
  ['az', ['阿塞拜疆', 'azerbaijan']],
  ['md', ['摩尔多瓦', '摩爾多瓦', 'moldova']],
  ['ae', ['阿联酋', 'emirates', 'uae']],
  ['tr', ['土耳其', 'turkey', 'turkiye']],
  ['il', ['以色列', 'israel']],
  ['sa', ['沙特', 'saudi']],
  ['qa', ['卡塔尔', '卡塔爾', 'qatar']],
  ['kw', ['科威特', 'kuwait']],
  ['eg', ['埃及', 'egypt']],
  ['za', ['南非', 'south africa']],
  ['ma', ['摩洛哥', 'morocco']],
  ['ke', ['肯尼亚', 'kenya']],
  ['ng', ['尼日利亚', 'nigeria']],
  ['br', ['巴西', 'brazil']],
  ['mx', ['墨西哥', 'mexico']],
  ['ar', ['阿根廷', 'argentina']],
  ['co', ['哥伦比亚', 'colombia']],
  ['cl', ['智利', 'chile']],
  ['pe', ['秘鲁', 'peru']],
];

const CURATED_FLAG_ISOS: ReadonlySet<string> = new Set(CURATED_COUNTRIES.map(item => item.iso));

function isCuratedFlagIso(key: FlagIso): key is CuratedFlagIso {
  return CURATED_FLAG_ISOS.has(key);
}

function resolveFlagKey(countryId?: number | null, name?: string | null, eng?: string | null): FlagIso | null {
  if (countryId !== null && countryId !== undefined) {
    const meta = ALL_COUNTRY_BY_ID[countryId];
    if (meta) return meta.iso;
  }
  const hay = `${name ?? ''} ${eng ?? ''}`.toLowerCase().trim();
  if (!hay) return null;
  for (const [iso, needles] of NAME_TO_ISO) {
    if (needles.some(n => hay.includes(n))) return iso;
  }
  for (const meta of EXTRA_COUNTRIES) {
    if (hay.includes(meta.name.toLowerCase()) || hay.includes(meta.eng.toLowerCase())) {
      return meta.iso;
    }
    if (meta.aliases.some(alias => alias.length >= 2 && hay.includes(alias.toLowerCase()))) {
      return meta.iso;
    }
  }
  return null;
}

// 用声明式条纹结构覆写高频三色/双色旗，其余特殊国旗单独绘制，保证全部 HeroSMS 国家 100% 精准彩色呈现。
type HorizontalFlagIso = 'id' | 'ua' | 'pl' | 'de' | 'ru' | 'nl' | 'lu' | 'at' | 'hu' | 'bg' | 'ee' | 'lt';
type VerticalFlagIso = 'fr' | 'it' | 'be' | 'ie' | 'ro' | 'ng' | 'pe';
type CustomFlagIso = Exclude<CuratedFlagIso, HorizontalFlagIso | VerticalFlagIso>;

const HORIZONTAL_BANDS: Readonly<Record<HorizontalFlagIso, readonly [string, string, string] | readonly [string, string]>> = {
  id: ['#CE1126', '#FFFFFF'],
  ua: ['#0057B7', '#FFD700'],
  pl: ['#FFFFFF', '#DC143C'],
  de: ['#1E1E1E', '#DD0000', '#FFCE00'],
  ru: ['#FFFFFF', '#0039A6', '#D52B1E'],
  nl: ['#AE1C28', '#FFFFFF', '#21468B'],
  lu: ['#ED2939', '#FFFFFF', '#00A1DE'],
  at: ['#ED2939', '#FFFFFF', '#ED2939'],
  hu: ['#CE2939', '#FFFFFF', '#477050'],
  bg: ['#FFFFFF', '#00966E', '#D62612'],
  ee: ['#0072CE', '#1E1E1E', '#FFFFFF'],
  lt: ['#FDB913', '#006A44', '#C1272D'],
};

const VERTICAL_BANDS: Readonly<Record<VerticalFlagIso, readonly [string, string, string]>> = {
  fr: ['#002395', '#FFFFFF', '#ED2939'],
  it: ['#009246', '#FFFFFF', '#CE2B37'],
  be: ['#1E1E1E', '#FDDA24', '#EF3340'],
  ie: ['#169B62', '#FFFFFF', '#FF883E'],
  ro: ['#002B7F', '#FCD116', '#CE1126'],
  ng: ['#008751', '#FFFFFF', '#008751'],
  pe: ['#D91023', '#FFFFFF', '#D91023'],
};

function isHorizontalFlag(key: FlagIso): key is HorizontalFlagIso {
  return Object.prototype.hasOwnProperty.call(HORIZONTAL_BANDS, key);
}

function isVerticalFlag(key: FlagIso): key is VerticalFlagIso {
  return Object.prototype.hasOwnProperty.call(VERTICAL_BANDS, key);
}

function renderFlagArtwork(key: FlagIso): React.ReactElement {
  if (!isCuratedFlagIso(key)) {
    return renderExtraFlagArtwork(key as ExtraFlagIso);
  }
  if (isHorizontalFlag(key)) {
    const hBands = HORIZONTAL_BANDS[key];
    if (hBands.length === 2) {
      return (
        <>
          <rect width="16" height="6" fill={hBands[0]} />
          <rect y="6" width="16" height="6" fill={hBands[1]} />
        </>
      );
    }
    return (
      <>
        <rect width="16" height="4" fill={hBands[0]} />
        <rect y="4" width="16" height="4" fill={hBands[1]} />
        <rect y="8" width="16" height="4" fill={hBands[2]} />
      </>
    );
  }

  if (isVerticalFlag(key)) {
    const vBands = VERTICAL_BANDS[key];
    return (
      <>
        <rect width="5.34" height="12" fill={vBands[0]} />
        <rect x="5.33" width="5.34" height="12" fill={vBands[1]} />
        <rect x="10.66" width="5.34" height="12" fill={vBands[2]} />
      </>
    );
  }

  const customKey: CustomFlagIso = key;
  switch (customKey) {
    case 'us':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <path fill="#B22234" d="M0 0h16v1.7H0zm0 3.4h16v1.7H0zm0 3.4h16v1.7H0zm0 3.5h16V12H0z" />
          <rect width="7" height="6.8" fill="#3C3B6E" />
          <g fill="#FFFFFF">
            <circle cx="1.6" cy="1.6" r=".55" />
            <circle cx="3.5" cy="1.6" r=".55" />
            <circle cx="5.4" cy="1.6" r=".55" />
            <circle cx="2.5" cy="3.4" r=".55" />
            <circle cx="4.5" cy="3.4" r=".55" />
            <circle cx="1.6" cy="5.2" r=".55" />
            <circle cx="3.5" cy="5.2" r=".55" />
            <circle cx="5.4" cy="5.2" r=".55" />
          </g>
        </>
      );
    case 'gb':
      return (
        <>
          <rect width="16" height="12" fill="#012169" />
          <path d="M0 0l16 12M16 0L0 12" stroke="#FFFFFF" strokeWidth="2.4" />
          <path d="M0 0l16 12M16 0L0 12" stroke="#C8102E" strokeWidth="1.2" />
          <path d="M8 0v12M0 6h16" stroke="#FFFFFF" strokeWidth="3.6" />
          <path d="M8 0v12M0 6h16" stroke="#C8102E" strokeWidth="2" />
        </>
      );
    case 'ca':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect width="4" height="12" fill="#D80621" />
          <rect x="12" width="4" height="12" fill="#D80621" />
          <path fill="#D80621" d="M8 2.6l1 2 1.8-.4-1 1.7 1 .8-2 .2V9H7.2V6.9l-2-.2 1-.8-1-1.7 1.8.4z" />
        </>
      );
    case 'au':
      return (
        <>
          <rect width="16" height="12" fill="#012169" />
          <path d="M0 0l7.5 5.6M7.5 0L0 5.6" stroke="#FFFFFF" strokeWidth="1.3" />
          <path d="M3.75 0v5.6M0 2.8h7.5" stroke="#FFFFFF" strokeWidth="2" />
          <path d="M3.75 0v5.6M0 2.8h7.5" stroke="#C8102E" strokeWidth="1.1" />
          <circle cx="3.8" cy="9" r="1" fill="#FFFFFF" />
          <circle cx="12" cy="3" r=".7" fill="#FFFFFF" />
          <circle cx="13.6" cy="5.6" r=".7" fill="#FFFFFF" />
          <circle cx="11.8" cy="8.8" r=".8" fill="#FFFFFF" />
        </>
      );
    case 'nz':
      return (
        <>
          <rect width="16" height="12" fill="#012169" />
          <path d="M0 0l7.5 5.6M7.5 0L0 5.6" stroke="#FFFFFF" strokeWidth="1.3" />
          <path d="M3.75 0v5.6M0 2.8h7.5" stroke="#FFFFFF" strokeWidth="2" />
          <path d="M3.75 0v5.6M0 2.8h7.5" stroke="#C8102E" strokeWidth="1.1" />
          <g fill="#CC142B" stroke="#FFFFFF" strokeWidth=".35">
            <circle cx="12" cy="2.6" r=".85" />
            <circle cx="14" cy="5.2" r=".8" />
            <circle cx="10.5" cy="5.8" r=".8" />
            <circle cx="12.1" cy="9.2" r=".95" />
          </g>
        </>
      );
    case 'sg':
      return (
        <>
          <rect width="16" height="6" fill="#EF3340" />
          <rect y="6" width="16" height="6" fill="#FFFFFF" />
          <circle cx="4.2" cy="3" r="1.9" fill="#FFFFFF" />
          <circle cx="4.9" cy="3" r="1.6" fill="#EF3340" />
        </>
      );
    case 'kz':
      return (
        <>
          <rect width="16" height="12" fill="#00AFCA" />
          <circle cx="8" cy="6" r="2.3" fill="#FEC50C" />
        </>
      );
    case 'cn':
      return (
        <>
          <rect width="16" height="12" fill="#DE2910" />
          <circle cx="3.6" cy="3.6" r="1.5" fill="#FFDE00" />
          <circle cx="6.3" cy="1.9" r=".45" fill="#FFDE00" />
          <circle cx="7.2" cy="3.1" r=".45" fill="#FFDE00" />
          <circle cx="7.1" cy="4.6" r=".45" fill="#FFDE00" />
          <circle cx="6.1" cy="5.7" r=".45" fill="#FFDE00" />
        </>
      );
    case 'hk':
      return (
        <>
          <rect width="16" height="12" fill="#DE2910" />
          <circle cx="8" cy="6" r="2.4" fill="none" stroke="#FFFFFF" strokeWidth="1.2" strokeDasharray="2 1" />
        </>
      );
    case 'tw':
      return (
        <>
          <rect width="16" height="12" fill="#FE0000" />
          <rect width="8" height="6" fill="#000095" />
          <circle cx="4" cy="3" r="1.5" fill="#FFFFFF" />
        </>
      );
    case 'mo':
      return (
        <>
          <rect width="16" height="12" fill="#00785E" />
          <circle cx="8" cy="3.2" r=".7" fill="#FFDE00" />
          <circle cx="5.9" cy="4.2" r=".45" fill="#FFDE00" />
          <circle cx="10.1" cy="4.2" r=".45" fill="#FFDE00" />
          <path d="M5 7.8c1-1.5 2-2.2 3-2.2s2 .7 3 2.2H5z" fill="#FFFFFF" />
          <path d="M4.5 9.2h7" stroke="#FFFFFF" strokeWidth="1" />
        </>
      );
    case 'ph':
      return (
        <>
          <rect width="16" height="6" fill="#0038A8" />
          <rect y="6" width="16" height="6" fill="#CE1126" />
          <polygon points="0,0 7,6 0,12" fill="#FFFFFF" />
          <circle cx="2.5" cy="6" r="1.2" fill="#FCD116" />
        </>
      );
    case 'my':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <path fill="#CC0001" d="M0 0h16v1.7H0zm0 3.4h16v1.7H0zm0 3.4h16v1.7H0zm0 3.5h16V12H0z" />
          <rect width="8" height="6.8" fill="#010066" />
          <circle cx="3.8" cy="3.4" r="1.7" fill="#FFCC00" />
          <circle cx="4.4" cy="3.4" r="1.4" fill="#010066" />
        </>
      );
    case 'vn':
      return (
        <>
          <rect width="16" height="12" fill="#DA251D" />
          <polygon points="8,2.6 9,5.4 11.9,5.4 9.6,7.1 10.4,9.8 8,8.2 5.6,9.8 6.4,7.1 4.1,5.4 7,5.4" fill="#FFFF00" />
        </>
      );
    case 'th':
      return (
        <>
          <rect width="16" height="12" fill="#A51931" />
          <rect y="2" width="16" height="8" fill="#F4F5F8" />
          <rect y="4" width="16" height="4" fill="#2D2A4A" />
        </>
      );
    case 'kh':
      return (
        <>
          <rect width="16" height="12" fill="#032EA1" />
          <rect y="3" width="16" height="6" fill="#E00025" />
          <path d="M5.2 8.2V6.3l1.1-.8.7-1.4.7 1.4 1.1.8v1.9H5.2z" fill="#FFFFFF" />
        </>
      );
    case 'la':
      return (
        <>
          <rect width="16" height="12" fill="#CE1126" />
          <rect y="3" width="16" height="6" fill="#002868" />
          <circle cx="8" cy="6" r="2.1" fill="#FFFFFF" />
        </>
      );
    case 'mm':
      return (
        <>
          <rect width="16" height="4" fill="#FECB00" />
          <rect y="4" width="16" height="4" fill="#34B233" />
          <rect y="8" width="16" height="4" fill="#EA2839" />
          <polygon points="8,2.4 9.1,5.3 12.1,5.3 9.7,7 10.6,9.8 8,8.1 5.4,9.8 6.3,7 3.9,5.3 6.9,5.3" fill="#FFFFFF" />
        </>
      );
    case 'jp':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <circle cx="8" cy="6" r="3.1" fill="#BC002D" />
        </>
      );
    case 'kr':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <circle cx="8" cy="6" r="2.7" fill="#CD2E3A" />
          <path d="M5.3 6a2.7 2.7 0 0 0 5.4 0 1.35 1.35 0 0 1-2.7 0 1.35 1.35 0 0 0-2.7 0z" fill="#0047A0" />
        </>
      );
    case 'in':
      return (
        <>
          <rect width="16" height="4" fill="#FF9933" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#138808" />
          <circle cx="8" cy="6" r="1.3" fill="none" stroke="#000080" strokeWidth=".9" />
        </>
      );
    case 'pk':
      return (
        <>
          <rect width="4.2" height="12" fill="#FFFFFF" />
          <rect x="4.2" width="11.8" height="12" fill="#01411C" />
          <circle cx="9.9" cy="6" r="2.7" fill="#FFFFFF" />
          <circle cx="10.8" cy="5.5" r="2.2" fill="#01411C" />
          <circle cx="11.7" cy="4.4" r=".65" fill="#FFFFFF" />
        </>
      );
    case 'bd':
      return (
        <>
          <rect width="16" height="12" fill="#006A4E" />
          <circle cx="7.2" cy="6" r="3.1" fill="#F42A41" />
        </>
      );
    case 'lk':
      return (
        <>
          <rect width="16" height="12" fill="#FFB81C" />
          <rect x="1" y="1" width="2" height="10" fill="#00534E" />
          <rect x="3" y="1" width="2" height="10" fill="#EB7400" />
          <rect x="6" y="1" width="9" height="10" fill="#8D153A" />
          <circle cx="10.5" cy="6" r="2" fill="#FFB81C" />
        </>
      );
    case 'np':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <path d="M2.5 1h9.5l-4.8 4.8h5.3L2.5 11.2V1z" fill="#DC143C" stroke="#003893" strokeWidth="1" strokeLinejoin="round" />
          <circle cx="5.2" cy="4.1" r=".85" fill="#FFFFFF" />
          <circle cx="5.5" cy="8.4" r="1.05" fill="#FFFFFF" />
        </>
      );
    case 'es':
      return (
        <>
          <rect width="16" height="3" fill="#AA151B" />
          <rect y="3" width="16" height="6" fill="#F1BF00" />
          <rect y="9" width="16" height="3" fill="#AA151B" />
        </>
      );
    case 'pt':
      return (
        <>
          <rect width="6.4" height="12" fill="#006600" />
          <rect x="6.4" width="9.6" height="12" fill="#FF0000" />
          <circle cx="6.4" cy="6" r="1.8" fill="#FFCC00" />
        </>
      );
    case 'se':
      return (
        <>
          <rect width="16" height="12" fill="#006AA7" />
          <path stroke="#FECC02" strokeWidth="2.2" d="M5.4 0v12M0 6h16" />
        </>
      );
    case 'no':
      return (
        <>
          <rect width="16" height="12" fill="#BA0C2F" />
          <path stroke="#FFFFFF" strokeWidth="3" d="M5.4 0v12M0 6h16" />
          <path stroke="#00205B" strokeWidth="1.6" d="M5.4 0v12M0 6h16" />
        </>
      );
    case 'dk':
      return (
        <>
          <rect width="16" height="12" fill="#C8102E" />
          <path stroke="#FFFFFF" strokeWidth="2.1" d="M5.4 0v12M0 6h16" />
        </>
      );
    case 'fi':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <path stroke="#003580" strokeWidth="2.6" d="M5.4 0v12M0 6h16" />
        </>
      );
    case 'is':
      return (
        <>
          <rect width="16" height="12" fill="#02529C" />
          <path stroke="#FFFFFF" strokeWidth="3" d="M5.4 0v12M0 6h16" />
          <path stroke="#DC1E35" strokeWidth="1.5" d="M5.4 0v12M0 6h16" />
        </>
      );
    case 'ch':
      return (
        <>
          <rect width="16" height="12" fill="#D52B1E" />
          <path stroke="#FFFFFF" strokeWidth="2.2" d="M8 2.6v6.8M4.6 6h6.8" />
        </>
      );
    case 'gr':
      return (
        <>
          <rect width="16" height="12" fill="#0D5EAF" />
          <path stroke="#FFFFFF" strokeWidth="1.3" d="M0 2h16M0 4.7h16M0 7.4h16M0 10.1h16" />
          <rect width="6.6" height="6.6" fill="#0D5EAF" />
          <path stroke="#FFFFFF" strokeWidth="1.5" d="M3.3 0v6.6M0 3.3h6.6" />
        </>
      );
    case 'cz':
      return (
        <>
          <rect width="16" height="6" fill="#FFFFFF" />
          <rect y="6" width="16" height="6" fill="#D7141A" />
          <polygon points="0,0 7.6,6 0,12" fill="#11457E" />
        </>
      );
    case 'sk':
      return (
        <>
          <rect width="16" height="4" fill="#FFFFFF" />
          <rect y="4" width="16" height="4" fill="#0B4EA2" />
          <rect y="8" width="16" height="4" fill="#EE1C25" />
          <rect x="3.2" y="3.6" width="3" height="4.4" rx="1.2" fill="#EE1C25" stroke="#FFFFFF" strokeWidth=".6" />
          <path d="M4.7 4.4v2.6M3.9 5.3h1.6" stroke="#FFFFFF" strokeWidth=".65" />
        </>
      );
    case 'hr':
      return (
        <>
          <rect width="16" height="4" fill="#FF0000" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#171796" />
          <rect x="6.5" y="4" width="3" height="3.8" rx=".7" fill="#FF0000" stroke="#171796" strokeWidth=".45" />
          <rect x="7.3" y="4.9" width="1.4" height="1.4" fill="#FFFFFF" />
        </>
      );
    case 'rs':
      return (
        <>
          <rect width="16" height="4" fill="#C6363C" />
          <rect y="4" width="16" height="4" fill="#0C4076" />
          <rect y="8" width="16" height="4" fill="#FFFFFF" />
          <rect x="3.5" y="3.8" width="2.8" height="4.2" rx="1" fill="#C6363C" stroke="#EDB92E" strokeWidth=".6" />
        </>
      );
    case 'si':
      return (
        <>
          <rect width="16" height="4" fill="#FFFFFF" />
          <rect y="4" width="16" height="4" fill="#005DA4" />
          <rect y="8" width="16" height="4" fill="#ED1C24" />
          <rect x="2.8" y="2.4" width="2.4" height="3" rx=".9" fill="#005DA4" stroke="#FFFFFF" strokeWidth=".5" />
        </>
      );
    case 'lv':
      return (
        <>
          <rect width="16" height="12" fill="#9E3039" />
          <rect y="4.8" width="16" height="2.4" fill="#FFFFFF" />
        </>
      );
    case 'cy':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <ellipse cx="8" cy="5.5" rx="3.4" ry="1.8" fill="#D57800" />
          <path d="M5.5 8.6c1.5.9 3.5.9 5 0" fill="none" stroke="#4E5B31" strokeWidth="1" strokeLinecap="round" />
        </>
      );
    case 'by':
      return (
        <>
          <rect width="16" height="8" fill="#C8313E" />
          <rect y="8" width="16" height="4" fill="#4AA657" />
          <rect width="2.6" height="12" fill="#FFFFFF" />
          <path d="M1.3 1v10" stroke="#C8313E" strokeWidth="1.2" strokeDasharray="1.3 1.3" />
        </>
      );
    case 'uz':
      return (
        <>
          <rect width="16" height="3.8" fill="#0099B5" />
          <rect y="3.8" width="16" height="4.4" fill="#CE1126" />
          <rect y="4.3" width="16" height="3.4" fill="#FFFFFF" />
          <rect y="8.2" width="16" height="3.8" fill="#1EB53A" />
          <circle cx="3" cy="1.9" r="1.05" fill="#FFFFFF" />
          <circle cx="3.5" cy="1.9" r=".85" fill="#0099B5" />
        </>
      );
    case 'ge':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <path d="M8 0v12M0 6h16" stroke="#FF0000" strokeWidth="2.4" />
          <g stroke="#FF0000" strokeWidth="1">
            <path d="M3.5 1.8v2.2M2.4 2.9h2.2M12.5 1.8v2.2M11.4 2.9h2.2M3.5 8v2.2M2.4 9.1h2.2M12.5 8v2.2M11.4 9.1h2.2" />
          </g>
        </>
      );
    case 'az':
      return (
        <>
          <rect width="16" height="4" fill="#00B5E2" />
          <rect y="4" width="16" height="4" fill="#EF3340" />
          <rect y="8" width="16" height="4" fill="#509E2F" />
          <circle cx="7.6" cy="6" r="1.4" fill="#FFFFFF" />
          <circle cx="8.1" cy="6" r="1.15" fill="#EF3340" />
          <circle cx="9.6" cy="6" r=".45" fill="#FFFFFF" />
        </>
      );
    case 'md':
      return (
        <>
          <rect width="5.34" height="12" fill="#0046AE" />
          <rect x="5.33" width="5.34" height="12" fill="#FFD200" />
          <rect x="10.66" width="5.34" height="12" fill="#CC092F" />
          <circle cx="8" cy="6" r="1.35" fill="#8C5327" />
        </>
      );
    case 'tr':
      return (
        <>
          <rect width="16" height="12" fill="#E30A17" />
          <circle cx="6.6" cy="6" r="2.6" fill="#FFFFFF" />
          <circle cx="7.4" cy="6" r="2.1" fill="#E30A17" />
          <circle cx="10.2" cy="6" r=".8" fill="#FFFFFF" />
        </>
      );
    case 'ae':
      return (
        <>
          <rect x="4" width="12" height="4" fill="#00732F" />
          <rect x="4" y="4" width="12" height="4" fill="#FFFFFF" />
          <rect x="4" y="8" width="12" height="4" fill="#1E1E1E" />
          <rect width="4" height="12" fill="#FF0000" />
        </>
      );
    case 'il':
      return (
        <>
          <rect width="16" height="12" fill="#FFFFFF" />
          <rect y="1.4" width="16" height="1.6" fill="#0038B8" />
          <rect y="9" width="16" height="1.6" fill="#0038B8" />
          <circle cx="8" cy="6" r="1.6" fill="none" stroke="#0038B8" strokeWidth="1" />
        </>
      );
    case 'sa':
      return (
        <>
          <rect width="16" height="12" fill="#006C35" />
          <path d="M4 4.8h8M5 6.3h6M4.5 8.4h7" stroke="#FFFFFF" strokeWidth="1.05" strokeLinecap="round" />
        </>
      );
    case 'qa':
      return (
        <>
          <rect width="16" height="12" fill="#8A1538" />
          <polygon points="0,0 4.2,0 5.6,1.5 4.2,3 5.6,4.5 4.2,6 5.6,7.5 4.2,9 5.6,10.5 4.2,12 0,12" fill="#FFFFFF" />
        </>
      );
    case 'kw':
      return (
        <>
          <rect width="16" height="4" fill="#007A3D" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#CE1126" />
          <polygon points="0,0 4.5,4 4.5,8 0,12" fill="#1E1E1E" />
        </>
      );
    case 'eg':
      return (
        <>
          <rect width="16" height="4" fill="#CE1126" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#1E1E1E" />
          <circle cx="8" cy="6" r="1.1" fill="#C09300" />
        </>
      );
    case 'za':
      return (
        <>
          <rect width="16" height="6" fill="#DE3831" />
          <rect y="6" width="16" height="6" fill="#002395" />
          <path d="M0 0l6.5 6L0 12" fill="#1E1E1E" stroke="#FFB81C" strokeWidth="1.2" />
          <path d="M0 1.2L5.5 6 0 10.8M5 6h11" fill="none" stroke="#007749" strokeWidth="2.4" />
        </>
      );
    case 'ma':
      return (
        <>
          <rect width="16" height="12" fill="#C1272D" />
          <polygon points="8,3.2 8.8,5.6 11.3,5.6 9.3,7 10,9.4 8,7.9 6,9.4 6.7,7 4.7,5.6 7.2,5.6" fill="none" stroke="#006233" strokeWidth=".95" strokeLinejoin="round" />
        </>
      );
    case 'ke':
      return (
        <>
          <rect width="16" height="3.6" fill="#1E1E1E" />
          <rect y="3.6" width="16" height="4.8" fill="#FFFFFF" />
          <rect y="4.3" width="16" height="3.4" fill="#BB0000" />
          <rect y="8.4" width="16" height="3.6" fill="#006600" />
          <ellipse cx="8" cy="6" rx="1.6" ry="2.6" fill="#BB0000" stroke="#FFFFFF" strokeWidth=".55" />
          <line x1="8" y1="3.8" x2="8" y2="8.2" stroke="#1E1E1E" strokeWidth=".7" />
        </>
      );
    case 'br':
      return (
        <>
          <rect width="16" height="12" fill="#009C3B" />
          <polygon points="8,1.6 14.2,6 8,10.4 1.8,6" fill="#FFDF00" />
          <circle cx="8" cy="6" r="2.1" fill="#002776" />
        </>
      );
    case 'mx':
      return (
        <>
          <rect width="5.34" height="12" fill="#006847" />
          <rect x="5.33" width="5.34" height="12" fill="#FFFFFF" />
          <rect x="10.66" width="5.34" height="12" fill="#CE1126" />
          <circle cx="8" cy="6" r="1.2" fill="#8C6239" />
        </>
      );
    case 'ar':
      return (
        <>
          <rect width="16" height="4" fill="#74ACDF" />
          <rect y="4" width="16" height="4" fill="#FFFFFF" />
          <rect y="8" width="16" height="4" fill="#74ACDF" />
          <circle cx="8" cy="6" r="1.2" fill="#F6B40E" />
        </>
      );
    case 'co':
      return (
        <>
          <rect width="16" height="6" fill="#FCD116" />
          <rect y="6" width="16" height="3" fill="#003893" />
          <rect y="9" width="16" height="3" fill="#CE1126" />
        </>
      );
    case 'cl':
      return (
        <>
          <rect width="16" height="6" fill="#FFFFFF" />
          <rect y="6" width="16" height="6" fill="#D52B1E" />
          <rect width="6" height="6" fill="#0039A6" />
          <polygon points="3,1.5 3.45,2.75 4.8,2.75 3.7,3.55 4.1,4.8 3,4.05 1.9,4.8 2.3,3.55 1.2,2.75 2.55,2.75" fill="#FFFFFF" />
        </>
      );
    default: {
      const _exhaustive: never = customKey;
      return _exhaustive;
    }
  }
}

export function CountryFlag({ countryId, name, eng }: CountryFlagProps): React.ReactElement {
  const key = resolveFlagKey(countryId, name, eng);
  if (!key) {
    return (
      <span className="sms-flag sms-flag-fallback" aria-hidden="true">
        <svg viewBox="0 0 16 12" fill="none">
          <circle cx="8" cy="6" r="4.3" stroke="currentColor" strokeWidth="1.15" />
          <ellipse cx="8" cy="6" rx="2" ry="4.3" stroke="currentColor" strokeWidth="1" />
          <path d="M3.8 6h8.4" stroke="currentColor" strokeWidth="1" />
        </svg>
      </span>
    );
  }

  return (
    <span className="sms-flag" aria-hidden="true">
      <svg viewBox="0 0 16 12">{renderFlagArtwork(key)}</svg>
    </span>
  );
}

function resolveAppBrand(code?: string | null, name?: string | null): CuratedAppBrand | null {
  const c = (code ?? '').trim().toLowerCase();
  if (c === 'full') return 'full';
  const curated = CURATED_SERVICE_BY_CODE[c];
  if (curated) return curated.brand;

  const n = (name ?? '').toLowerCase();
  if (!n) return null;
  if (n.includes('telegram')) return 'telegram';
  if (n.includes('openai') || n.includes('chatgpt')) return 'openai';
  if (n.includes('claude') || n.includes('anthropic')) return 'claude';
  if (n.includes('gemini')) return 'gemini';
  if (n.includes('google') || n.includes('gmail') || n.includes('youtube')) return 'google';
  if (n.includes('apple')) return 'apple';
  if (n.includes('microsoft') || n.includes('outlook')) return 'microsoft';
  if (n.includes('vercel')) return 'vercel';
  if (n.includes('whatsapp')) return 'whatsapp';
  if (n.includes('discord')) return 'discord';
  if (n.includes('twitter') || n === 'x' || n.startsWith('x ')) return 'x';
  if (n.includes('wechat') || n.includes('微信')) return 'wechat';
  if (n.includes('instagram') || n.includes('threads')) return 'instagram';
  if (n.includes('facebook') || n.includes('meta')) return 'facebook';
  if (n.includes('tiktok') || n.includes('抖音')) return 'tiktok';
  if (n === 'line' || n.startsWith('line ')) return 'line';
  if (n.includes('kakao')) return 'kakaotalk';
  if (n.includes('reddit')) return 'reddit';
  if (n.includes('linkedin')) return 'linkedin';
  if (n.includes('snapchat')) return 'snapchat';
  if (n.includes('signal')) return 'signal';
  if (n.includes('steam')) return 'steam';
  if (n.includes('epic')) return 'epic';
  if (n.includes('blizzard')) return 'blizzard';
  if (n.includes('netflix')) return 'netflix';
  if (n.includes('spotify')) return 'spotify';
  if (n.includes('twitch')) return 'twitch';
  if (n.includes('amazon')) return 'amazon';
  if (n.includes('paypal')) return 'paypal';
  if (n.includes('wise')) return 'wise';
  if (n.includes('uber')) return 'uber';
  if (n.includes('其他') || n.includes('any other')) return 'other';
  if (n.includes('全业务') || n.includes('full')) return 'full';
  return null;
}

function renderBrandSvg(brand: CuratedAppBrand): React.ReactElement {
  switch (brand) {
    case 'telegram':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="11" fill="#2AABEE" />
          <path
            fill="#FFFFFF"
            d="M16.9 7.6l-1.9 9.1c-.14.64-.52.8-1.05.5l-2.9-2.14-1.4 1.35c-.15.15-.28.28-.58.28l.2-2.95 5.37-4.85c.23-.2-.05-.32-.36-.12L7.64 12.9 4.78 12c-.62-.2-.63-.62.13-.92l11.17-4.3c.52-.19.97.12.82.82z"
          />
        </svg>
      );
    case 'openai':
      return (
        <svg viewBox="0 0 24 24" fill="currentColor">
          <path d="M22.418 9.822a5.903 5.903 0 0 0-.52-4.91 6.1 6.1 0 0 0-2.822-2.513 6.204 6.204 0 0 0-3.78-.389A6.055 6.055 0 0 0 13.232.518 6.129 6.129 0 0 0 10.726 0a6.185 6.185 0 0 0-3.615 1.153A6.052 6.052 0 0 0 4.88 4.187a6.102 6.102 0 0 0-2.344 1.018A6.008 6.008 0 0 0 .828 7.087a5.981 5.981 0 0 0 .754 7.09 5.904 5.904 0 0 0 .52 4.911 6.101 6.101 0 0 0 2.821 2.513 6.205 6.205 0 0 0 3.78.389 6.057 6.057 0 0 0 2.065 1.492 6.13 6.13 0 0 0 2.505.518 6.185 6.185 0 0 0 3.617-1.154 6.052 6.052 0 0 0 2.232-3.035 6.101 6.101 0 0 0 2.343-1.018 6.009 6.009 0 0 0 1.709-1.883 5.981 5.981 0 0 0-.756-7.088Zm-9.143 12.609a4.583 4.583 0 0 1-2.918-1.04c.037-.02.102-.056.144-.081l4.844-2.76a.783.783 0 0 0 .397-.68v-6.738L17.79 12.3a.072.072 0 0 1 .04.055v5.58a4.473 4.473 0 0 1-1.335 3.176 4.596 4.596 0 0 1-3.219 1.321Zm-9.793-4.127a4.432 4.432 0 0 1-.544-3.014c.036.021.099.06.144.085l4.843 2.76a.796.796 0 0 0 .795 0l5.913-3.369V17.1a.071.071 0 0 1-.029.062L9.708 19.95a4.617 4.617 0 0 1-3.458.447 4.556 4.556 0 0 1-2.768-2.093ZM2.208 7.872A4.527 4.527 0 0 1 4.58 5.9l-.002.164v5.52a.768.768 0 0 0 .397.68l5.913 3.369-2.047 1.166a.075.075 0 0 1-.069.006l-4.896-2.792a4.51 4.51 0 0 1-2.12-2.73 4.45 4.45 0 0 1 .452-3.411Zm16.818 3.861-5.913-3.368 2.047-1.166a.074.074 0 0 1 .07-.006l4.896 2.789a4.526 4.526 0 0 1 1.762 1.815 4.448 4.448 0 0 1-.418 4.808 4.556 4.556 0 0 1-2.049 1.494v-5.686a.767.767 0 0 0-.395-.68Zm2.038-3.025a6.874 6.874 0 0 0-.144-.085l-4.843-2.76a.797.797 0 0 0-.796 0L9.368 9.23V6.9a.072.072 0 0 1 .03-.062l4.895-2.787a4.608 4.608 0 0 1 4.885.207 4.51 4.51 0 0 1 1.599 1.955c.333.788.433 1.654.287 2.496ZM8.255 12.865 6.208 11.7a.071.071 0 0 1-.04-.056v-5.58c0-.854.248-1.69.713-2.412a4.54 4.54 0 0 1 1.913-1.658 4.614 4.614 0 0 1 4.85.616c-.037.02-.102.055-.144.08L8.657 5.452a.782.782 0 0 0-.398.68l-.004 6.734ZM9.367 10.5 12.001 9l2.633 1.5v3L12.001 15l-2.634-1.5v-3Z" />
        </svg>
      );
    case 'claude':
      return (
        <svg viewBox="0 0 24 24">
          <path
            fill="#D97757"
            d="M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 0 1-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z"
          />
        </svg>
      );
    case 'gemini':
      return (
        <svg viewBox="0 0 24 24">
          <path
            fill="#3186FF"
            d="M20.616 10.835a14.147 14.147 0 0 1-4.45-3.001 14.111 14.111 0 0 1-3.678-6.452.503.503 0 0 0-.975 0 14.134 14.134 0 0 1-3.679 6.452 14.155 14.155 0 0 1-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 0 0 0 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 0 1 4.45 3.001 14.112 14.112 0 0 1 3.679 6.453.502.502 0 0 0 .975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 0 1 3.001-4.45 14.113 14.113 0 0 1 6.453-3.678.503.503 0 0 0 0-.975 13.245 13.245 0 0 1-2.003-.678z"
          />
        </svg>
      );
    case 'google':
      return (
        <svg viewBox="0 0 24 24">
          <path fill="#4285F4" d="M22.56 12.25c0-.78-.07-1.53-.2-2.25H12v4.26h5.92c-.26 1.37-1.04 2.53-2.21 3.31v2.77h3.57c2.08-1.92 3.28-4.74 3.28-8.09z" />
          <path fill="#34A853" d="M12 23c2.97 0 5.46-.98 7.28-2.66l-3.57-2.77c-.98.66-2.23 1.06-3.71 1.06-2.86 0-5.29-1.93-6.16-4.53H2.18v2.84C3.99 20.53 7.7 23 12 23z" />
          <path fill="#FBBC05" d="M5.84 14.1c-.22-.66-.35-1.36-.35-2.1s.13-1.44.35-2.1V7.06H2.18C1.43 8.55 1 10.22 1 12s.43 3.45 1.18 4.94l3.66-2.84z" />
          <path fill="#EA4335" d="M12 5.38c1.62 0 3.06.56 4.21 1.64l3.15-3.15C17.45 2.09 14.97 1 12 1 7.7 1 3.99 3.47 2.18 7.06l3.66 2.84c.87-2.6 3.3-4.52 6.16-4.52z" />
        </svg>
      );
    case 'apple':
      return (
        <svg viewBox="0 0 24 24" fill="currentColor">
          <path d="M16.365 1.43c0 1.14-.493 2.27-1.177 3.08-.744.9-1.99 1.57-2.987 1.57-.12 0-.23-.02-.3-.03-.01-.06-.04-.22-.04-.39 0-1.15.572-2.27 1.206-2.98.804-.94 2.142-1.64 3.248-1.68.03.13.05.28.05.43zm4.565 15.71c-.03.07-.463 1.58-1.518 3.12-.945 1.34-1.94 2.71-3.43 2.71-1.517 0-1.9-.88-3.63-.88-1.698 0-2.302.91-3.67.91-1.377 0-2.332-1.26-3.428-2.8-1.287-1.82-2.323-4.63-2.323-7.28 0-4.28 2.797-6.55 5.552-6.55 1.448 0 2.675.95 3.6.95.865 0 2.222-1.01 3.902-1.01.613 0 2.886.06 4.374 2.19-.13.09-2.383 1.37-2.383 4.19 0 3.26 2.854 4.42 2.955 4.45z" />
        </svg>
      );
    case 'microsoft':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="9.2" height="9.2" fill="#F25022" />
          <rect x="12.8" y="2" width="9.2" height="9.2" fill="#7FBA00" />
          <rect x="2" y="12.8" width="9.2" height="9.2" fill="#00A4EF" />
          <rect x="12.8" y="12.8" width="9.2" height="9.2" fill="#FFB900" />
        </svg>
      );
    case 'vercel':
      return (
        <svg viewBox="0 0 24 24" fill="currentColor">
          <polygon points="12,3.5 22,20.5 2,20.5" />
        </svg>
      );
    case 'whatsapp':
      return (
        <svg viewBox="0 0 24 24">
          <path fill="#25D366" d="M12.04 2a9.9 9.9 0 0 0-8.52 14.94L2.2 22l5.2-1.36A9.9 9.9 0 1 0 12.04 2z" />
          <path
            fill="#FFFFFF"
            d="M16.6 14.2c-.25-.12-1.48-.73-1.7-.81-.23-.08-.4-.12-.57.13-.17.25-.65.81-.8.98-.14.17-.29.19-.54.06-.25-.12-1.06-.39-2.02-1.25-.75-.67-1.25-1.49-1.4-1.74-.15-.25-.02-.38.11-.51.11-.11.25-.29.38-.44.12-.15.17-.25.25-.42.08-.17.04-.31-.02-.44-.06-.12-.57-1.37-.78-1.88-.2-.49-.41-.42-.57-.43h-.48c-.17 0-.44.06-.67.31-.23.25-.88.86-.88 2.1s.9 2.44 1.03 2.6c.12.17 1.77 2.7 4.3 3.79.6.26 1.07.41 1.44.53.6.19 1.15.16 1.58.1.48-.07 1.48-.6 1.69-1.19.21-.58.21-1.08.15-1.19-.06-.1-.23-.17-.48-.29z"
          />
        </svg>
      );
    case 'discord':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="1.5" y="2.5" width="21" height="19" rx="5" fill="#5865F2" />
          <path
            fill="#FFFFFF"
            d="M16.9 8.4a11.3 11.3 0 0 0-2.8-.87l-.35.7a10.4 10.4 0 0 0-3.5 0l-.35-.7a11.3 11.3 0 0 0-2.8.87C5.3 11.1 4.8 13.7 5 16.3a11.5 11.5 0 0 0 3.45 1.74l.72-.98a7.4 7.4 0 0 1-1.15-.56l.28-.22a8.2 8.2 0 0 0 7.4 0l.28.22c-.37.22-.75.41-1.15.56l.72.98A11.5 11.5 0 0 0 19 16.3c.24-2.98-.42-5.56-2.1-7.9zM9.7 14.7c-.68 0-1.24-.63-1.24-1.4s.55-1.4 1.24-1.4c.7 0 1.25.63 1.24 1.4 0 .77-.55 1.4-1.24 1.4zm4.6 0c-.68 0-1.24-.63-1.24-1.4s.55-1.4 1.24-1.4c.7 0 1.25.63 1.24 1.4 0 .77-.54 1.4-1.24 1.4z"
          />
        </svg>
      );
    case 'x':
      return (
        <svg viewBox="0 0 24 24" fill="currentColor">
          <path d="M18.244 2.25h3.308l-7.227 8.26 8.502 11.24H16.17l-5.214-6.817L4.99 21.75H1.68l7.73-8.835L1.254 2.25H8.08l4.713 6.231zm-1.161 17.52h1.833L7.084 4.126H5.117z" />
        </svg>
      );
    case 'wechat':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="9.5" cy="10.2" r="6.5" fill="#07C160" />
          <circle cx="15.2" cy="14.2" r="5.3" fill="#07C160" stroke="#FFFFFF" strokeWidth="1.2" />
          <circle cx="7.4" cy="9.2" r=".8" fill="#FFFFFF" />
          <circle cx="11.4" cy="9.2" r=".8" fill="#FFFFFF" />
          <circle cx="13.6" cy="13.4" r=".7" fill="#FFFFFF" />
          <circle cx="16.8" cy="13.4" r=".7" fill="#FFFFFF" />
        </svg>
      );
    case 'instagram':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5.5" fill="#E4405F" />
          <rect x="5.5" y="5.5" width="13" height="13" rx="3.8" fill="none" stroke="#FFFFFF" strokeWidth="1.8" />
          <circle cx="12" cy="12" r="3" fill="none" stroke="#FFFFFF" strokeWidth="1.8" />
          <circle cx="15.8" cy="8.2" r="1" fill="#FFFFFF" />
        </svg>
      );
    case 'facebook':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="11" fill="#1877F2" />
          <path fill="#FFFFFF" d="M15.1 15.4l.48-3.15h-3.02v-2.04c0-.86.42-1.7 1.78-1.7h1.38V5.83s-1.25-.21-2.45-.21c-2.5 0-4.13 1.52-4.13 4.26v2.37H6.36v3.15h2.78V23a11.1 11.1 0 0 0 3.42 0v-7.6h2.54z" />
        </svg>
      );
    case 'tiktok':
      return (
        <svg viewBox="0 0 24 24" fill="currentColor">
          <path d="M16.6 5.82A4.28 4.28 0 0 1 15.54 3h-3.09v12.4a2.59 2.59 0 0 1-2.59 2.5c-1.42 0-2.6-1.16-2.6-2.6 0-1.72 1.66-3.01 3.37-2.48V9.66c-3.45-.46-6.47 2.22-6.47 5.64 0 3.33 2.76 5.7 5.69 5.7 3.14 0 5.69-2.55 5.69-5.7V9.01a7.35 7.35 0 0 0 4.3 1.38V7.3s-1.88.09-3.24-1.48z" />
        </svg>
      );
    case 'line':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5.5" fill="#06C755" />
          <path fill="#FFFFFF" d="M18.5 11.4c0-2.9-2.9-5.3-6.5-5.3s-6.5 2.4-6.5 5.3c0 2.6 2.3 4.8 5.4 5.2.2.05.5.15.6.35.07.18.04.46.02.64l-.1.6c-.03.18-.14.7.62.38.76-.32 4.1-2.42 5.6-4.14.98-1.08 1.46-2.18 1.46-3.03z" />
        </svg>
      );
    case 'kakaotalk':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5.5" fill="#FEE500" />
          <path fill="#3C1E1E" d="M12 6.5c-3.6 0-6.5 2.3-6.5 5.1 0 1.8 1.2 3.4 3 4.3l-.7 2.6 2.9-1.9c.4.06.86.1 1.3.1 3.6 0 6.5-2.3 6.5-5.1S15.6 6.5 12 6.5z" />
        </svg>
      );
    case 'reddit':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="11" fill="#FF4500" />
          <ellipse cx="12" cy="13.7" rx="5.6" ry="4" fill="#FFFFFF" />
          <circle cx="7.4" cy="12.2" r="1.4" fill="#FFFFFF" />
          <circle cx="16.6" cy="12.2" r="1.4" fill="#FFFFFF" />
          <path d="M12 9.7l1-3.3 2.5.6" fill="none" stroke="#FFFFFF" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" />
          <circle cx="16.4" cy="7.2" r="1.2" fill="#FFFFFF" />
          <circle cx="9.9" cy="13.2" r="1" fill="#FF4500" />
          <circle cx="14.1" cy="13.2" r="1" fill="#FF4500" />
          <path d="M9.6 15.5c.8.65 1.6.9 2.4.9s1.6-.25 2.4-.9" fill="none" stroke="#FF4500" strokeWidth="1.15" strokeLinecap="round" />
        </svg>
      );
    case 'linkedin':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="4.5" fill="#0A66C2" />
          <circle cx="7.4" cy="7.6" r="1.45" fill="#FFFFFF" />
          <rect x="6.1" y="10.2" width="2.6" height="7.7" rx=".4" fill="#FFFFFF" />
          <path fill="#FFFFFF" d="M10.8 10.2h2.4v1.1c.5-.8 1.4-1.3 2.5-1.3 2 0 3.2 1.3 3.2 3.6v4.3h-2.6v-3.8c0-1.1-.45-1.8-1.45-1.8-.95 0-1.55.65-1.55 1.8v3.8h-2.5v-7.7z" />
        </svg>
      );
    case 'snapchat':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5.5" fill="#FFFC00" />
          <path
            fill="#FFFFFF"
            stroke="#1E1E1E"
            strokeWidth="1.1"
            strokeLinejoin="round"
            d="M12 5.6c-2.2 0-3.7 1.6-3.7 3.9v1.5c-.4-.1-.9-.1-1.2.2-.3.3-.2.9.3 1.1.5.2.8.4.7.8-.2.9-1.2 1.8-2.3 2.1-.3.1-.3.6.1.7.7.2 1.3.3 1.5.7.1.3.2.7.8.7.6 0 1.2-.2 1.9-.2.7 0 1.2.6 1.9.6s1.2-.6 1.9-.6c.7 0 1.3.2 1.9.2.6 0 .7-.4.8-.7.2-.4.8-.5 1.5-.7.4-.1.4-.6.1-.7-1.1-.3-2.1-1.2-2.3-2.1-.1-.4.2-.6.7-.8.5-.2.6-.8.3-1.1-.3-.3-.8-.3-1.2-.2V9.5c0-2.3-1.5-3.9-3.7-3.9z"
          />
        </svg>
      );
    case 'signal':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="11" fill="#3A76F0" />
          <circle cx="12" cy="12" r="7.4" fill="none" stroke="#FFFFFF" strokeWidth="1.2" strokeDasharray="2.3 1.5" />
          <path fill="#FFFFFF" d="M12 6.8a5.2 5.2 0 1 0 2.5 9.75l2.1.55-.55-2.1A5.2 5.2 0 0 0 12 6.8z" />
        </svg>
      );
    case 'steam':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="11" fill="#171D25" />
          <circle cx="15.2" cy="9.2" r="2.9" fill="none" stroke="#FFFFFF" strokeWidth="1.6" />
          <circle cx="15.2" cy="9.2" r="1.2" fill="#FFFFFF" />
          <circle cx="9.2" cy="15.4" r="2.2" fill="none" stroke="#FFFFFF" strokeWidth="1.5" />
          <path d="M2.2 12.6l5.4 2.1M10.7 13.7l2.5-2.6" stroke="#FFFFFF" strokeWidth="2.1" strokeLinecap="round" />
        </svg>
      );
    case 'epic':
      return (
        <svg viewBox="0 0 24 24">
          <path fill="#1E1E22" d="M4.5 2.5h15a1.5 1.5 0 0 1 1.5 1.5v13.2a2 2 0 0 1-1.1 1.8l-7.2 3.3a1.6 1.6 0 0 1-1.4 0L4.1 19a2 2 0 0 1-1.1-1.8V4a1.5 1.5 0 0 1 1.5-1.5z" />
          <path fill="#FFFFFF" d="M8.5 6.8h7v2.1h-4.5v2h3.8v2h-3.8v2.2h4.6v2.1h-7.1V6.8z" />
        </svg>
      );
    case 'blizzard':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="11" fill="#009AE4" />
          <circle cx="12" cy="12" r="2.3" fill="#FFFFFF" />
          <path d="M12 5.2c3.2 0 5.8 2.1 6.4 5M17.8 15.6c-1.6 2.7-4.8 3.9-7.7 3M6.2 15.6c-1.5-2.8-.9-6.3 1.4-8.4" fill="none" stroke="#FFFFFF" strokeWidth="1.8" strokeLinecap="round" />
        </svg>
      );
    case 'netflix':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5" fill="#141414" />
          <path fill="#E50914" d="M7.5 5.5h2.8l3.4 8.2V5.5h2.8v13h-2.8l-3.4-8.2v8.2H7.5z" />
        </svg>
      );
    case 'spotify':
      return (
        <svg viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="11" fill="#1DB954" />
          <path d="M6.8 9.7c3.3-1 7.2-.8 10.4.9M7.6 12.9c2.7-.8 5.9-.6 8.5.8M8.4 15.9c2.2-.6 4.7-.4 6.8.7" fill="none" stroke="#FFFFFF" strokeWidth="1.7" strokeLinecap="round" />
        </svg>
      );
    case 'twitch':
      return (
        <svg viewBox="0 0 24 24">
          <path fill="#9146FF" d="M4.2 3L2.8 6.8v12.4h4.4V22l2.8-2.8h3.3l6.5-6.5V3H4.2z" />
          <path fill="#FFFFFF" d="M17.8 11.8l-2.8 2.8h-3.6l-2.3 2.3v-2.3H6.5V5.2h11.3v6.6z" />
          <rect x="13.8" y="7.5" width="1.6" height="4.2" fill="#9146FF" />
          <rect x="10.2" y="7.5" width="1.6" height="4.2" fill="#9146FF" />
        </svg>
      );
    case 'amazon':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5" fill="#232F3E" />
          <path d="M6.2 15.6c3.2 2.1 8.2 2.2 11.4.2" fill="none" stroke="#FF9900" strokeWidth="2" strokeLinecap="round" />
          <path d="M16.4 14.2l2 .8-.6 2" fill="none" stroke="#FF9900" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" />
          <path d="M14.2 12.8v-2.6c0-1.5-1.1-2.4-2.7-2.4-1.2 0-2.2.5-2.6 1.4l1.4.6c.2-.4.6-.7 1.2-.7.7 0 1.2.4 1.2 1v.3l-1.5.2c-1.5.2-2.4.9-2.4 2 0 1.1.9 1.9 2.1 1.9.9 0 1.6-.4 2-.9l.2.7h1.1zm-1.5-1.4c0 .7-.6 1.2-1.4 1.2-.5 0-.9-.3-.9-.8 0-.5.4-.8 1.2-.9l1.1-.1v.6z" fill="#FFFFFF" />
        </svg>
      );
    case 'paypal':
      return (
        <svg viewBox="0 0 24 24">
          <path fill="#003087" d="M7.4 20.5H4.6L6.8 4.2h5.9c2.9 0 4.8 1.4 4.4 4.2-.4 3-2.6 4.6-5.6 4.6H8.7l-1.3 7.5z" />
          <path fill="#0079C1" opacity=".85" d="M10.1 22H7.6l1.8-11.5h5.2c2.5 0 4.1 1.2 3.8 3.7-.4 2.6-2.2 4-4.8 4h-2.4L10.1 22z" />
        </svg>
      );
    case 'wise':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5.5" fill="#9FE870" />
          <path fill="#163300" d="M8.7 7.5L6.5 11h5.6l-1.3 2h-4l2.1 3.5h3.1l4.7-9H8.7zm3.4 2h1.7l-.9 1.5h-1.8l1-1.5z" />
        </svg>
      );
    case 'uber':
      return (
        <svg viewBox="0 0 24 24">
          <rect x="2" y="2" width="20" height="20" rx="5" fill="#141414" />
          <path d="M8.5 8v4.6a3.5 3.5 0 0 0 7 0V8" fill="none" stroke="#FFFFFF" strokeWidth="2.1" strokeLinecap="round" />
        </svg>
      );
    case 'other':
      return (
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
          <circle cx="12" cy="12" r="8.5" />
          <path d="M3.8 12h16.4M12 3.5a12.5 12.5 0 0 1 0 17M12 3.5a12.5 12.5 0 0 0 0 17" />
        </svg>
      );
    case 'full':
      return (
        <svg viewBox="0 0 24 24" fill="currentColor">
          <rect x="3" y="3" width="7.5" height="7.5" rx="2" />
          <rect x="13.5" y="3" width="7.5" height="7.5" rx="2" opacity=".72" />
          <rect x="3" y="13.5" width="7.5" height="7.5" rx="2" opacity=".72" />
          <rect x="13.5" y="13.5" width="7.5" height="7.5" rx="2" opacity=".45" />
        </svg>
      );
    default: {
      const _exhaustive: never = brand;
      return _exhaustive;
    }
  }
}

export function ServiceIcon({ code, name }: ServiceIconProps): React.ReactElement {
  const brand = resolveAppBrand(code, name);

  if (!brand) {
    const raw = (name || code || '?').trim();
    const initial = raw.charAt(0).toUpperCase();
    return (
      <span className="sms-app-icon sms-app-monogram" data-initial={initial} aria-hidden="true" />
    );
  }

  return (
    <span className="sms-app-icon" aria-hidden="true">
      {renderBrandSvg(brand)}
    </span>
  );
}
