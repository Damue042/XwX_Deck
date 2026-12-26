import type { HeroSmsService } from '../types';

export type CuratedAppBrand =
  | 'telegram' | 'openai' | 'claude' | 'gemini' | 'google' | 'apple' | 'microsoft' | 'vercel'
  | 'whatsapp' | 'discord' | 'x' | 'wechat' | 'instagram' | 'facebook' | 'tiktok'
  | 'line' | 'kakaotalk' | 'reddit' | 'linkedin' | 'snapchat' | 'signal'
  | 'steam' | 'epic' | 'blizzard' | 'netflix' | 'spotify' | 'twitch'
  | 'amazon' | 'paypal' | 'wise' | 'uber' | 'other' | 'full';

export interface CuratedServiceMeta {
  readonly code: string;
  readonly name: string;
  readonly brand: CuratedAppBrand;
  readonly aliases: readonly string[];
}

// 只保留研发与日常海外账号验证真正高频使用的常见平台，按常用度排序。
// 每个 code 均已对照 HeroSMS getServicesList 真实目录核验。
export const CURATED_SERVICES: readonly CuratedServiceMeta[] = [
  { code: 'dr', name: 'OpenAI', brand: 'openai', aliases: ['openai', 'chatgpt', 'gpt', 'codex', 'sora'] },
  { code: 'tg', name: 'Telegram', brand: 'telegram', aliases: ['telegram', 'tg', '电报', '飞机', '纸飞机'] },
  { code: 'acz', name: 'Claude', brand: 'claude', aliases: ['claude', 'anthropic'] },
  { code: 'anj', name: 'Gemini', brand: 'gemini', aliases: ['gemini', 'google ai', 'aistudio'] },
  { code: 'go', name: 'Google / Gmail / YouTube', brand: 'google', aliases: ['google', 'gmail', 'youtube', '谷歌', '油管', '谷歌邮箱'] },
  { code: 'wx', name: 'Apple', brand: 'apple', aliases: ['apple', '苹果', 'icloud', 'ios', 'app store'] },
  { code: 'mm', name: 'Microsoft', brand: 'microsoft', aliases: ['microsoft', '微软', 'outlook', 'azure', 'hotmail', 'bing'] },
  { code: 'amb', name: 'Vercel', brand: 'vercel', aliases: ['vercel'] },
  { code: 'wa', name: 'WhatsApp', brand: 'whatsapp', aliases: ['whatsapp', 'wa'] },
  { code: 'ds', name: 'Discord', brand: 'discord', aliases: ['discord', 'dc'] },
  { code: 'tw', name: 'X (Twitter)', brand: 'x', aliases: ['twitter', 'x', '推特'] },
  { code: 'wb', name: 'WeChat', brand: 'wechat', aliases: ['wechat', '微信', 'weixin'] },
  { code: 'ig', name: 'Instagram', brand: 'instagram', aliases: ['instagram', 'ins', 'threads'] },
  { code: 'fb', name: 'Facebook', brand: 'facebook', aliases: ['facebook', 'fb', 'meta', '脸书'] },
  { code: 'lf', name: 'TikTok', brand: 'tiktok', aliases: ['tiktok', 'douyin', '抖音'] },
  { code: 'me', name: 'LINE', brand: 'line', aliases: ['line'] },
  { code: 'kt', name: 'KakaoTalk', brand: 'kakaotalk', aliases: ['kakao', 'kakaotalk'] },
  { code: 'bnl', name: 'Reddit', brand: 'reddit', aliases: ['reddit'] },
  { code: 'tn', name: 'LinkedIn', brand: 'linkedin', aliases: ['linkedin', '领英'] },
  { code: 'fu', name: 'Snapchat', brand: 'snapchat', aliases: ['snapchat', 'snap'] },
  { code: 'bw', name: 'Signal', brand: 'signal', aliases: ['signal'] },
  { code: 'mt', name: 'Steam', brand: 'steam', aliases: ['steam', '蒸汽'] },
  { code: 'blm', name: 'Epic Games', brand: 'epic', aliases: ['epic', 'epic games'] },
  { code: 'bz', name: 'Blizzard', brand: 'blizzard', aliases: ['blizzard', '暴雪', 'battle.net', '战网'] },
  { code: 'nf', name: 'Netflix', brand: 'netflix', aliases: ['netflix', '奈飞', '网飞'] },
  { code: 'alj', name: 'Spotify', brand: 'spotify', aliases: ['spotify'] },
  { code: 'hb', name: 'Twitch', brand: 'twitch', aliases: ['twitch'] },
  { code: 'am', name: 'Amazon', brand: 'amazon', aliases: ['amazon', '亚马逊', 'aws'] },
  { code: 'ts', name: 'PayPal', brand: 'paypal', aliases: ['paypal', '贝宝'] },
  { code: 'bo', name: 'Wise', brand: 'wise', aliases: ['wise'] },
  { code: 'ub', name: 'Uber', brand: 'uber', aliases: ['uber', '优步'] },
  { code: 'ot', name: '其他服务', brand: 'other', aliases: ['other', 'any other', '其他', '其他服务', '通用'] },
];

export const CURATED_SERVICE_BY_CODE: Readonly<Record<string, CuratedServiceMeta>> = Object.fromEntries(
  CURATED_SERVICES.map(item => [item.code, item]),
);

const CURATED_SERVICE_RANK: Readonly<Record<string, number>> = Object.fromEntries(
  CURATED_SERVICES.map((item, index) => [item.code, index]),
);

export type CuratedFlagIso =
  | 'us' | 'gb' | 'ca' | 'hk' | 'tw' | 'mo' | 'cn' | 'jp' | 'kr' | 'sg'
  | 'au' | 'nz' | 'de' | 'fr' | 'nl' | 'it' | 'es' | 'pt' | 'be' | 'ch'
  | 'at' | 'ie' | 'se' | 'no' | 'dk' | 'fi' | 'is' | 'lu' | 'gr' | 'pl'
  | 'cz' | 'ro' | 'hu' | 'sk' | 'bg' | 'hr' | 'rs' | 'si' | 'ee' | 'lv'
  | 'lt' | 'cy' | 'ua' | 'ru' | 'kz' | 'by' | 'uz' | 'ge' | 'az' | 'md'
  | 'id' | 'my' | 'ph' | 'vn' | 'th' | 'kh' | 'la' | 'mm' | 'in' | 'pk'
  | 'bd' | 'lk' | 'np' | 'ae' | 'tr' | 'il' | 'sa' | 'qa' | 'kw' | 'eg'
  | 'za' | 'ma' | 'ke' | 'ng' | 'br' | 'mx' | 'ar' | 'co' | 'cl' | 'pe';

export type ExtraFlagIso =
  | 'tz' | 'kg' | 'mg' | 'cd' | 'ht' | 'ci' | 'gm' | 'ye' | 'gh' | 'cm'
  | 'td' | 'iq' | 'ir' | 'dz' | 'sn' | 'gn' | 'ml' | 've' | 'et' | 'mn'
  | 'af' | 'ug' | 'ao' | 'pg' | 'mz' | 'py' | 'hn' | 'tn' | 'ni' | 'tl'
  | 'bo' | 'cr' | 'gt' | 'zw' | 'pr' | 'sd' | 'tg' | 'sv' | 'ly' | 'jm'
  | 'tt' | 'ec' | 'sz' | 'om' | 'ba' | 'do' | 'sy' | 'pa' | 'cu' | 'mr'
  | 'sl' | 'jo' | 'bb' | 'bi' | 'bj' | 'bn' | 'bs' | 'bw' | 'bz' | 'cf'
  | 'dm' | 'gd' | 'gw' | 'gy' | 'km' | 'kn' | 'lr' | 'ls' | 'mw' | 'na'
  | 'ne' | 'rw' | 'sr' | 'tj' | 'mc' | 'bh' | 'zm' | 'am' | 'so' | 'cg'
  | 'bf' | 'lb' | 'ga' | 'al' | 'uy' | 'mu' | 'bt' | 'mv' | 'tm' | 'lc'
  | 'vc' | 'gq' | 'dj' | 'ag' | 'ky' | 'me' | 'er' | 'ss' | 'st' | 'aw'
  | 'ms' | 'ai' | 'mk' | 'sc' | 'nc' | 'cv' | 'ps' | 'fj' | 'ws' | 'mt'
  | 'li' | 'gi' | 'xk' | 'nu';

export type FlagIso = CuratedFlagIso | ExtraFlagIso;

export interface CuratedCountryMeta {
  readonly id: number;
  readonly iso: FlagIso;
  readonly name: string;
  readonly eng: string;
  readonly dial: string;
  readonly aliases: readonly string[];
}

// 常见国家与地区清单：统一简体中文地名（修正上游繁体/机翻地名），全量配备国旗 SVG 与中英/ISO 搜索别名。
export const CURATED_COUNTRIES: readonly CuratedCountryMeta[] = [
  // 北美与大洋洲
  { id: 187, iso: 'us', name: '美国', eng: 'USA', dial: '1', aliases: ['us', 'usa', 'united states', 'america', '美利坚'] },
  { id: 12, iso: 'us', name: '美国（虚拟）', eng: 'USA Virtual', dial: '1', aliases: ['us', 'usa', 'united states', '美国'] },
  { id: 36, iso: 'ca', name: '加拿大', eng: 'Canada', dial: '1', aliases: ['ca', 'canada'] },
  { id: 175, iso: 'au', name: '澳大利亚', eng: 'Australia', dial: '61', aliases: ['au', 'australia', '澳洲', '澳大利亞'] },
  { id: 67, iso: 'nz', name: '新西兰', eng: 'New Zealand', dial: '64', aliases: ['nz', 'new zealand', '纽西兰'] },
  // 东亚与港澳台
  { id: 14, iso: 'hk', name: '香港', eng: 'Hong Kong', dial: '852', aliases: ['hk', 'hong kong', '中国香港'] },
  { id: 55, iso: 'tw', name: '台湾', eng: 'Taiwan', dial: '886', aliases: ['tw', 'taiwan', '中国台湾', '台灣'] },
  { id: 20, iso: 'mo', name: '澳门', eng: 'Macao', dial: '853', aliases: ['mo', 'macao', 'macau', '中国澳门', '澳門'] },
  { id: 182, iso: 'jp', name: '日本', eng: 'Japan', dial: '81', aliases: ['jp', 'japan'] },
  { id: 190, iso: 'kr', name: '韩国', eng: 'South Korea', dial: '82', aliases: ['kr', 'korea', 'south korea', '韓國'] },
  { id: 3, iso: 'cn', name: '中国', eng: 'China', dial: '86', aliases: ['cn', 'china', '中国大陆'] },
  // 东南亚与南亚
  { id: 196, iso: 'sg', name: '新加坡', eng: 'Singapore', dial: '65', aliases: ['sg', 'singapore', '狮城'] },
  { id: 7, iso: 'my', name: '马来西亚', eng: 'Malaysia', dial: '60', aliases: ['my', 'malaysia', '大马'] },
  { id: 6, iso: 'id', name: '印度尼西亚', eng: 'Indonesia', dial: '62', aliases: ['id', 'indonesia', '印尼'] },
  { id: 4, iso: 'ph', name: '菲律宾', eng: 'Philippines', dial: '63', aliases: ['ph', 'philippines'] },
  { id: 10, iso: 'vn', name: '越南', eng: 'Vietnam', dial: '84', aliases: ['vn', 'vietnam'] },
  { id: 52, iso: 'th', name: '泰国', eng: 'Thailand', dial: '66', aliases: ['th', 'thailand'] },
  { id: 24, iso: 'kh', name: '柬埔寨', eng: 'Cambodia', dial: '855', aliases: ['kh', 'cambodia'] },
  { id: 25, iso: 'la', name: '老挝', eng: 'Laos', dial: '856', aliases: ['la', 'laos'] },
  { id: 5, iso: 'mm', name: '缅甸', eng: 'Myanmar', dial: '95', aliases: ['mm', 'myanmar', 'burma'] },
  { id: 22, iso: 'in', name: '印度', eng: 'India', dial: '91', aliases: ['in', 'india'] },
  { id: 66, iso: 'pk', name: '巴基斯坦', eng: 'Pakistan', dial: '92', aliases: ['pk', 'pakistan'] },
  { id: 60, iso: 'bd', name: '孟加拉国', eng: 'Bangladesh', dial: '880', aliases: ['bd', 'bangladesh'] },
  { id: 64, iso: 'lk', name: '斯里兰卡', eng: 'Sri Lanka', dial: '94', aliases: ['lk', 'sri lanka'] },
  { id: 81, iso: 'np', name: '尼泊尔', eng: 'Nepal', dial: '977', aliases: ['np', 'nepal', '尼泊爾'] },
  // 西欧与北欧
  { id: 16, iso: 'gb', name: '英国', eng: 'United Kingdom', dial: '44', aliases: ['uk', 'gb', 'england', 'britain', '英格兰'] },
  { id: 43, iso: 'de', name: '德国', eng: 'Germany', dial: '49', aliases: ['de', 'germany'] },
  { id: 78, iso: 'fr', name: '法国', eng: 'France', dial: '33', aliases: ['fr', 'france', '法國'] },
  { id: 48, iso: 'nl', name: '荷兰', eng: 'Netherlands', dial: '31', aliases: ['nl', 'netherlands', 'holland', '荷蘭'] },
  { id: 86, iso: 'it', name: '意大利', eng: 'Italy', dial: '39', aliases: ['it', 'italy', '義大利'] },
  { id: 56, iso: 'es', name: '西班牙', eng: 'Spain', dial: '34', aliases: ['es', 'spain'] },
  { id: 117, iso: 'pt', name: '葡萄牙', eng: 'Portugal', dial: '351', aliases: ['pt', 'portugal'] },
  { id: 82, iso: 'be', name: '比利时', eng: 'Belgium', dial: '32', aliases: ['be', 'belgium', '比利時'] },
  { id: 173, iso: 'ch', name: '瑞士', eng: 'Switzerland', dial: '41', aliases: ['ch', 'switzerland'] },
  { id: 50, iso: 'at', name: '奥地利', eng: 'Austria', dial: '43', aliases: ['at', 'austria'] },
  { id: 23, iso: 'ie', name: '爱尔兰', eng: 'Ireland', dial: '353', aliases: ['ie', 'ireland'] },
  { id: 46, iso: 'se', name: '瑞典', eng: 'Sweden', dial: '46', aliases: ['se', 'sweden'] },
  { id: 174, iso: 'no', name: '挪威', eng: 'Norway', dial: '47', aliases: ['no', 'norway'] },
  { id: 172, iso: 'dk', name: '丹麦', eng: 'Denmark', dial: '45', aliases: ['dk', 'denmark', '丹麥'] },
  { id: 163, iso: 'fi', name: '芬兰', eng: 'Finland', dial: '358', aliases: ['fi', 'finland'] },
  { id: 132, iso: 'is', name: '冰岛', eng: 'Iceland', dial: '354', aliases: ['is', 'iceland', '冰島'] },
  { id: 165, iso: 'lu', name: '卢森堡', eng: 'Luxembourg', dial: '352', aliases: ['lu', 'luxembourg'] },
  { id: 129, iso: 'gr', name: '希腊', eng: 'Greece', dial: '30', aliases: ['gr', 'greece', '希臘'] },
  // 中东欧与独联体
  { id: 15, iso: 'pl', name: '波兰', eng: 'Poland', dial: '48', aliases: ['pl', 'poland'] },
  { id: 63, iso: 'cz', name: '捷克', eng: 'Czech Republic', dial: '420', aliases: ['cz', 'czech', '捷克共和国'] },
  { id: 32, iso: 'ro', name: '罗马尼亚', eng: 'Romania', dial: '40', aliases: ['ro', 'romania'] },
  { id: 84, iso: 'hu', name: '匈牙利', eng: 'Hungary', dial: '36', aliases: ['hu', 'hungary'] },
  { id: 141, iso: 'sk', name: '斯洛伐克', eng: 'Slovakia', dial: '421', aliases: ['sk', 'slovakia'] },
  { id: 83, iso: 'bg', name: '保加利亚', eng: 'Bulgaria', dial: '359', aliases: ['bg', 'bulgaria', '保加利亞'] },
  { id: 45, iso: 'hr', name: '克罗地亚', eng: 'Croatia', dial: '385', aliases: ['hr', 'croatia'] },
  { id: 29, iso: 'rs', name: '塞尔维亚', eng: 'Serbia', dial: '381', aliases: ['rs', 'serbia'] },
  { id: 59, iso: 'si', name: '斯洛文尼亚', eng: 'Slovenia', dial: '386', aliases: ['si', 'slovenia'] },
  { id: 34, iso: 'ee', name: '爱沙尼亚', eng: 'Estonia', dial: '372', aliases: ['ee', 'estonia'] },
  { id: 49, iso: 'lv', name: '拉脱维亚', eng: 'Latvia', dial: '371', aliases: ['lv', 'latvia'] },
  { id: 44, iso: 'lt', name: '立陶宛', eng: 'Lithuania', dial: '370', aliases: ['lt', 'lithuania'] },
  { id: 77, iso: 'cy', name: '塞浦路斯', eng: 'Cyprus', dial: '357', aliases: ['cy', 'cyprus'] },
  { id: 1, iso: 'ua', name: '乌克兰', eng: 'Ukraine', dial: '380', aliases: ['ua', 'ukraine'] },
  { id: 0, iso: 'ru', name: '俄罗斯', eng: 'Russia', dial: '7', aliases: ['ru', 'russia'] },
  { id: 2, iso: 'kz', name: '哈萨克斯坦', eng: 'Kazakhstan', dial: '7', aliases: ['kz', 'kazakhstan', '哈萨克'] },
  { id: 51, iso: 'by', name: '白俄罗斯', eng: 'Belarus', dial: '375', aliases: ['by', 'belarus'] },
  { id: 40, iso: 'uz', name: '乌兹别克斯坦', eng: 'Uzbekistan', dial: '998', aliases: ['uz', 'uzbekistan'] },
  { id: 128, iso: 'ge', name: '格鲁吉亚', eng: 'Georgia', dial: '995', aliases: ['ge', 'georgia', '佐治亞州'] },
  { id: 35, iso: 'az', name: '阿塞拜疆', eng: 'Azerbaijan', dial: '994', aliases: ['az', 'azerbaijan'] },
  { id: 85, iso: 'md', name: '摩尔多瓦', eng: 'Moldova', dial: '373', aliases: ['md', 'moldova', '摩爾多瓦'] },
  // 中东与非洲
  { id: 95, iso: 'ae', name: '阿联酋', eng: 'UAE', dial: '971', aliases: ['ae', 'uae', 'dubai', '迪拜', '阿拉伯联合酋长国', '阿拉伯聯合酋長國'] },
  { id: 62, iso: 'tr', name: '土耳其', eng: 'Turkey', dial: '90', aliases: ['tr', 'turkey', 'turkiye'] },
  { id: 13, iso: 'il', name: '以色列', eng: 'Israel', dial: '972', aliases: ['il', 'israel'] },
  { id: 53, iso: 'sa', name: '沙特阿拉伯', eng: 'Saudi Arabia', dial: '966', aliases: ['sa', 'saudi', '沙特'] },
  { id: 111, iso: 'qa', name: '卡塔尔', eng: 'Qatar', dial: '974', aliases: ['qa', 'qatar', '卡塔爾'] },
  { id: 100, iso: 'kw', name: '科威特', eng: 'Kuwait', dial: '965', aliases: ['kw', 'kuwait'] },
  { id: 21, iso: 'eg', name: '埃及', eng: 'Egypt', dial: '20', aliases: ['eg', 'egypt'] },
  { id: 31, iso: 'za', name: '南非', eng: 'South Africa', dial: '27', aliases: ['za', 'south africa'] },
  { id: 37, iso: 'ma', name: '摩洛哥', eng: 'Morocco', dial: '212', aliases: ['ma', 'morocco'] },
  { id: 8, iso: 'ke', name: '肯尼亚', eng: 'Kenya', dial: '254', aliases: ['ke', 'kenya'] },
  { id: 19, iso: 'ng', name: '尼日利亚', eng: 'Nigeria', dial: '234', aliases: ['ng', 'nigeria'] },
  // 拉丁美洲
  { id: 73, iso: 'br', name: '巴西', eng: 'Brazil', dial: '55', aliases: ['br', 'brazil'] },
  { id: 54, iso: 'mx', name: '墨西哥', eng: 'Mexico', dial: '52', aliases: ['mx', 'mexico'] },
  { id: 39, iso: 'ar', name: '阿根廷', eng: 'Argentina', dial: '54', aliases: ['ar', 'argentina'] },
  { id: 33, iso: 'co', name: '哥伦比亚', eng: 'Colombia', dial: '57', aliases: ['co', 'colombia'] },
  { id: 151, iso: 'cl', name: '智利', eng: 'Chile', dial: '56', aliases: ['cl', 'chile'] },
  { id: 65, iso: 'pe', name: '秘鲁', eng: 'Peru', dial: '51', aliases: ['pe', 'peru'] },
];

export const CURATED_COUNTRY_BY_ID: Readonly<Record<number, CuratedCountryMeta>> = Object.fromEntries(
  CURATED_COUNTRIES.map(item => [item.id, item]),
);

// HeroSMS 其余全部国家与地区：补齐标准简体中文名（修正上游繁体/机翻地名）、国旗 ISO 与中英搜索别名。
export const EXTRA_COUNTRIES: readonly CuratedCountryMeta[] = [
  { id: 9, iso: 'tz', name: '坦桑尼亚', eng: 'Tanzania', dial: '255', aliases: ['tz', 'tanzania'] },
  { id: 11, iso: 'kg', name: '吉尔吉斯斯坦', eng: 'Kyrgyzstan', dial: '996', aliases: ['kg', 'kyrgyzstan', '吉尔吉斯'] },
  { id: 17, iso: 'mg', name: '马达加斯加', eng: 'Madagascar', dial: '261', aliases: ['mg', 'madagascar'] },
  { id: 18, iso: 'cd', name: '刚果（金）', eng: 'DR Congo', dial: '243', aliases: ['cd', 'drc', 'dr congo', '刚果', '刚果金', '刚果民主共和国'] },
  { id: 26, iso: 'ht', name: '海地', eng: 'Haiti', dial: '509', aliases: ['ht', 'haiti'] },
  { id: 27, iso: 'ci', name: '科特迪瓦', eng: 'Ivory Coast', dial: '225', aliases: ['ci', 'ivory coast', 'cote divoire', '象牙海岸'] },
  { id: 28, iso: 'gm', name: '冈比亚', eng: 'Gambia', dial: '220', aliases: ['gm', 'gambia'] },
  { id: 30, iso: 'ye', name: '也门', eng: 'Yemen', dial: '967', aliases: ['ye', 'yemen'] },
  { id: 38, iso: 'gh', name: '加纳', eng: 'Ghana', dial: '233', aliases: ['gh', 'ghana'] },
  { id: 41, iso: 'cm', name: '喀麦隆', eng: 'Cameroon', dial: '237', aliases: ['cm', 'cameroon'] },
  { id: 42, iso: 'td', name: '乍得', eng: 'Chad', dial: '235', aliases: ['td', 'chad'] },
  { id: 47, iso: 'iq', name: '伊拉克', eng: 'Iraq', dial: '964', aliases: ['iq', 'iraq'] },
  { id: 57, iso: 'ir', name: '伊朗', eng: 'Iran', dial: '98', aliases: ['ir', 'iran'] },
  { id: 58, iso: 'dz', name: '阿尔及利亚', eng: 'Algeria', dial: '213', aliases: ['dz', 'algeria'] },
  { id: 61, iso: 'sn', name: '塞内加尔', eng: 'Senegal', dial: '221', aliases: ['sn', 'senegal'] },
  { id: 68, iso: 'gn', name: '几内亚', eng: 'Guinea', dial: '224', aliases: ['gn', 'guinea'] },
  { id: 69, iso: 'ml', name: '马里', eng: 'Mali', dial: '223', aliases: ['ml', 'mali'] },
  { id: 70, iso: 've', name: '委内瑞拉', eng: 'Venezuela', dial: '58', aliases: ['ve', 'venezuela'] },
  { id: 71, iso: 'et', name: '埃塞俄比亚', eng: 'Ethiopia', dial: '251', aliases: ['et', 'ethiopia'] },
  { id: 72, iso: 'mn', name: '蒙古', eng: 'Mongolia', dial: '976', aliases: ['mn', 'mongolia', '蒙古国'] },
  { id: 74, iso: 'af', name: '阿富汗', eng: 'Afghanistan', dial: '93', aliases: ['af', 'afghanistan'] },
  { id: 75, iso: 'ug', name: '乌干达', eng: 'Uganda', dial: '256', aliases: ['ug', 'uganda'] },
  { id: 76, iso: 'ao', name: '安哥拉', eng: 'Angola', dial: '244', aliases: ['ao', 'angola'] },
  { id: 79, iso: 'pg', name: '巴布亚新几内亚', eng: 'Papua New Guinea', dial: '675', aliases: ['pg', 'papua', 'papua new guinea', '巴布亞新幾內亞'] },
  { id: 80, iso: 'mz', name: '莫桑比克', eng: 'Mozambique', dial: '258', aliases: ['mz', 'mozambique'] },
  { id: 87, iso: 'py', name: '巴拉圭', eng: 'Paraguay', dial: '595', aliases: ['py', 'paraguay'] },
  { id: 88, iso: 'hn', name: '洪都拉斯', eng: 'Honduras', dial: '504', aliases: ['hn', 'honduras'] },
  { id: 89, iso: 'tn', name: '突尼斯', eng: 'Tunisia', dial: '216', aliases: ['tn', 'tunisia'] },
  { id: 90, iso: 'ni', name: '尼加拉瓜', eng: 'Nicaragua', dial: '505', aliases: ['ni', 'nicaragua'] },
  { id: 91, iso: 'tl', name: '东帝汶', eng: 'Timor-Leste', dial: '670', aliases: ['tl', 'timor', 'timor-leste', 'east timor', '東帝汶'] },
  { id: 92, iso: 'bo', name: '玻利维亚', eng: 'Bolivia', dial: '591', aliases: ['bo', 'bolivia', '玻利維亞'] },
  { id: 93, iso: 'cr', name: '哥斯达黎加', eng: 'Costa Rica', dial: '506', aliases: ['cr', 'costa rica', '哥斯達黎加'] },
  { id: 94, iso: 'gt', name: '危地马拉', eng: 'Guatemala', dial: '502', aliases: ['gt', 'guatemala', '危地馬拉'] },
  { id: 96, iso: 'zw', name: '津巴布韦', eng: 'Zimbabwe', dial: '263', aliases: ['zw', 'zimbabwe', '津巴布韋'] },
  { id: 97, iso: 'pr', name: '波多黎各', eng: 'Puerto Rico', dial: '1', aliases: ['pr', 'puerto rico'] },
  { id: 98, iso: 'sd', name: '苏丹', eng: 'Sudan', dial: '249', aliases: ['sd', 'sudan', '蘇丹', '蘇丹蘇丹'] },
  { id: 99, iso: 'tg', name: '多哥', eng: 'Togo', dial: '228', aliases: ['tg', 'togo'] },
  { id: 101, iso: 'sv', name: '萨尔瓦多', eng: 'El Salvador', dial: '503', aliases: ['sv', 'salvador', 'el salvador', '薩爾瓦多'] },
  { id: 102, iso: 'ly', name: '利比亚', eng: 'Libya', dial: '218', aliases: ['ly', 'libya', '利比亞'] },
  { id: 103, iso: 'jm', name: '牙买加', eng: 'Jamaica', dial: '1', aliases: ['jm', 'jamaica', '牙買加'] },
  { id: 104, iso: 'tt', name: '特立尼达和多巴哥', eng: 'Trinidad and Tobago', dial: '1', aliases: ['tt', 'trinidad', 'tobago', '特立尼達和多巴哥'] },
  { id: 105, iso: 'ec', name: '厄瓜多尔', eng: 'Ecuador', dial: '593', aliases: ['ec', 'ecuador', '厄瓜多爾'] },
  { id: 106, iso: 'sz', name: '斯威士兰', eng: 'Eswatini', dial: '268', aliases: ['sz', 'swaziland', 'eswatini', '埃斯瓦蒂尼', '斯威士蘭'] },
  { id: 107, iso: 'om', name: '阿曼', eng: 'Oman', dial: '968', aliases: ['om', 'oman'] },
  { id: 108, iso: 'ba', name: '波黑', eng: 'Bosnia and Herzegovina', dial: '387', aliases: ['ba', 'bosnia', 'herzegovina', '波斯尼亚', '波斯尼亚和黑塞哥维那', '波斯尼亞和黑塞哥維那'] },
  { id: 109, iso: 'do', name: '多米尼加共和国', eng: 'Dominican Republic', dial: '1', aliases: ['do', 'dominican', '多米尼加', '多明尼加共和國'] },
  { id: 110, iso: 'sy', name: '叙利亚', eng: 'Syria', dial: '963', aliases: ['sy', 'syria', '敘利亞'] },
  { id: 112, iso: 'pa', name: '巴拿马', eng: 'Panama', dial: '507', aliases: ['pa', 'panama', '巴拿馬'] },
  { id: 113, iso: 'cu', name: '古巴', eng: 'Cuba', dial: '53', aliases: ['cu', 'cuba'] },
  { id: 114, iso: 'mr', name: '毛里塔尼亚', eng: 'Mauritania', dial: '222', aliases: ['mr', 'mauritania', '毛里塔尼亞'] },
  { id: 115, iso: 'sl', name: '塞拉利昂', eng: 'Sierra Leone', dial: '232', aliases: ['sl', 'sierra leone'] },
  { id: 116, iso: 'jo', name: '约旦', eng: 'Jordan', dial: '962', aliases: ['jo', 'jordan', '約旦'] },
  { id: 118, iso: 'bb', name: '巴巴多斯', eng: 'Barbados', dial: '1', aliases: ['bb', 'barbados'] },
  { id: 119, iso: 'bi', name: '布隆迪', eng: 'Burundi', dial: '257', aliases: ['bi', 'burundi'] },
  { id: 120, iso: 'bj', name: '贝宁', eng: 'Benin', dial: '229', aliases: ['bj', 'benin', '貝寧'] },
  { id: 121, iso: 'bn', name: '文莱', eng: 'Brunei', dial: '673', aliases: ['bn', 'brunei', '文萊'] },
  { id: 122, iso: 'bs', name: '巴哈马', eng: 'Bahamas', dial: '1', aliases: ['bs', 'bahamas', '巴哈馬'] },
  { id: 123, iso: 'bw', name: '博茨瓦纳', eng: 'Botswana', dial: '267', aliases: ['bw', 'botswana', '博茨瓦納'] },
  { id: 124, iso: 'bz', name: '伯利兹', eng: 'Belize', dial: '501', aliases: ['bz', 'belize', '伯利茲'] },
  { id: 125, iso: 'cf', name: '中非共和国', eng: 'Central African Republic', dial: '236', aliases: ['cf', 'central african', '中非', '中非共和國'] },
  { id: 126, iso: 'dm', name: '多米尼克', eng: 'Dominica', dial: '1', aliases: ['dm', 'dominica', '多米尼加'] },
  { id: 127, iso: 'gd', name: '格林纳达', eng: 'Grenada', dial: '1', aliases: ['gd', 'grenada', '格林納達'] },
  { id: 130, iso: 'gw', name: '几内亚比绍', eng: 'Guinea-Bissau', dial: '245', aliases: ['gw', 'guinea-bissau', '幾內亞比紹'] },
  { id: 131, iso: 'gy', name: '圭亚那', eng: 'Guyana', dial: '592', aliases: ['gy', 'guyana', '圭亞那'] },
  { id: 133, iso: 'km', name: '科摩罗', eng: 'Comoros', dial: '269', aliases: ['km', 'comoros', '科摩羅'] },
  { id: 134, iso: 'kn', name: '圣基茨和尼维斯', eng: 'Saint Kitts and Nevis', dial: '1', aliases: ['kn', 'saint kitts', 'nevis', '聖基茨和尼維斯'] },
  { id: 135, iso: 'lr', name: '利比里亚', eng: 'Liberia', dial: '231', aliases: ['lr', 'liberia', '利比里亞'] },
  { id: 136, iso: 'ls', name: '莱索托', eng: 'Lesotho', dial: '266', aliases: ['ls', 'lesotho', '萊索托'] },
  { id: 137, iso: 'mw', name: '马拉维', eng: 'Malawi', dial: '265', aliases: ['mw', 'malawi', '馬拉維'] },
  { id: 138, iso: 'na', name: '纳米比亚', eng: 'Namibia', dial: '264', aliases: ['na', 'namibia', '納米比亞'] },
  { id: 139, iso: 'ne', name: '尼日尔', eng: 'Niger', dial: '227', aliases: ['ne', 'niger', '尼日爾'] },
  { id: 140, iso: 'rw', name: '卢旺达', eng: 'Rwanda', dial: '250', aliases: ['rw', 'rwanda', '盧旺達'] },
  { id: 142, iso: 'sr', name: '苏里南', eng: 'Suriname', dial: '597', aliases: ['sr', 'suriname', '蘇里南'] },
  { id: 143, iso: 'tj', name: '塔吉克斯坦', eng: 'Tajikistan', dial: '992', aliases: ['tj', 'tajikistan'] },
  { id: 144, iso: 'mc', name: '摩纳哥', eng: 'Monaco', dial: '377', aliases: ['mc', 'monaco', '摩納哥'] },
  { id: 145, iso: 'bh', name: '巴林', eng: 'Bahrain', dial: '973', aliases: ['bh', 'bahrain'] },
  { id: 146, iso: 'fr', name: '留尼汪', eng: 'Reunion', dial: '262', aliases: ['re', 'reunion', '團圓', '留尼旺'] },
  { id: 147, iso: 'zm', name: '赞比亚', eng: 'Zambia', dial: '260', aliases: ['zm', 'zambia', '贊比亞'] },
  { id: 148, iso: 'am', name: '亚美尼亚', eng: 'Armenia', dial: '374', aliases: ['am', 'armenia', '亞美尼亞'] },
  { id: 149, iso: 'so', name: '索马里', eng: 'Somalia', dial: '252', aliases: ['so', 'somalia', '索馬里'] },
  { id: 150, iso: 'cg', name: '刚果（布）', eng: 'Congo', dial: '242', aliases: ['cg', 'congo', '刚果', '刚果布', '剛果', '刚果共和国'] },
  { id: 152, iso: 'bf', name: '布基纳法索', eng: 'Burkina Faso', dial: '226', aliases: ['bf', 'burkina', 'burkina faso', '布基納法索'] },
  { id: 153, iso: 'lb', name: '黎巴嫩', eng: 'Lebanon', dial: '961', aliases: ['lb', 'lebanon'] },
  { id: 154, iso: 'ga', name: '加蓬', eng: 'Gabon', dial: '241', aliases: ['ga', 'gabon'] },
  { id: 155, iso: 'al', name: '阿尔巴尼亚', eng: 'Albania', dial: '355', aliases: ['al', 'albania', '阿爾巴尼亞'] },
  { id: 156, iso: 'uy', name: '乌拉圭', eng: 'Uruguay', dial: '598', aliases: ['uy', 'uruguay', '烏拉圭'] },
  { id: 157, iso: 'mu', name: '毛里求斯', eng: 'Mauritius', dial: '230', aliases: ['mu', 'mauritius'] },
  { id: 158, iso: 'bt', name: '不丹', eng: 'Bhutan', dial: '975', aliases: ['bt', 'bhutan', '丁烷'] },
  { id: 159, iso: 'mv', name: '马尔代夫', eng: 'Maldives', dial: '960', aliases: ['mv', 'maldives'] },
  { id: 160, iso: 'fr', name: '瓜德罗普', eng: 'Guadeloupe', dial: '590', aliases: ['gp', 'guadeloupe', '瓜德罗普岛'] },
  { id: 161, iso: 'tm', name: '土库曼斯坦', eng: 'Turkmenistan', dial: '993', aliases: ['tm', 'turkmenistan'] },
  { id: 162, iso: 'fr', name: '法属圭亚那', eng: 'French Guiana', dial: '594', aliases: ['gf', 'french guiana'] },
  { id: 164, iso: 'lc', name: '圣卢西亚', eng: 'Saint Lucia', dial: '1', aliases: ['lc', 'saint lucia'] },
  { id: 166, iso: 'vc', name: '圣文森特和格林纳丁斯', eng: 'Saint Vincent and the Grenadines', dial: '1', aliases: ['vc', 'saint vincent', 'grenadines'] },
  { id: 167, iso: 'gq', name: '赤道几内亚', eng: 'Equatorial Guinea', dial: '240', aliases: ['gq', 'equatorial guinea'] },
  { id: 168, iso: 'dj', name: '吉布提', eng: 'Djibouti', dial: '253', aliases: ['dj', 'djibouti', '吉布地'] },
  { id: 169, iso: 'ag', name: '安提瓜和巴布达', eng: 'Antigua and Barbuda', dial: '1', aliases: ['ag', 'antigua', 'barbuda'] },
  { id: 170, iso: 'ky', name: '开曼群岛', eng: 'Cayman Islands', dial: '1', aliases: ['ky', 'cayman', 'cayman islands'] },
  { id: 171, iso: 'me', name: '黑山', eng: 'Montenegro', dial: '382', aliases: ['me', 'montenegro', '黑山共和国'] },
  { id: 176, iso: 'er', name: '厄立特里亚', eng: 'Eritrea', dial: '291', aliases: ['er', 'eritrea', '厄立特里亞'] },
  { id: 177, iso: 'ss', name: '南苏丹', eng: 'South Sudan', dial: '211', aliases: ['ss', 'south sudan', '南蘇丹'] },
  { id: 178, iso: 'st', name: '圣多美和普林西比', eng: 'Sao Tome and Principe', dial: '239', aliases: ['st', 'sao tome', 'principe', '聖多美和普林西比'] },
  { id: 179, iso: 'aw', name: '阿鲁巴', eng: 'Aruba', dial: '297', aliases: ['aw', 'aruba', '阿魯巴', '阿魯巴島'] },
  { id: 180, iso: 'ms', name: '蒙特塞拉特', eng: 'Montserrat', dial: '1', aliases: ['ms', 'montserrat'] },
  { id: 181, iso: 'ai', name: '安圭拉', eng: 'Anguilla', dial: '1', aliases: ['ai', 'anguilla', '安圭拉島'] },
  { id: 183, iso: 'mk', name: '北马其顿', eng: 'North Macedonia', dial: '389', aliases: ['mk', 'macedonia', 'north macedonia', '北馬其頓'] },
  { id: 184, iso: 'sc', name: '塞舌尔', eng: 'Seychelles', dial: '248', aliases: ['sc', 'seychelles', '塞舌爾', '塞舌爾共和國'] },
  { id: 185, iso: 'nc', name: '新喀里多尼亚', eng: 'New Caledonia', dial: '687', aliases: ['nc', 'new caledonia', '新喀裡多尼亞'] },
  { id: 186, iso: 'cv', name: '佛得角', eng: 'Cape Verde', dial: '238', aliases: ['cv', 'cape verde', 'cabo verde'] },
  { id: 188, iso: 'ps', name: '巴勒斯坦', eng: 'Palestine', dial: '970', aliases: ['ps', 'palestine'] },
  { id: 189, iso: 'fj', name: '斐济', eng: 'Fiji', dial: '679', aliases: ['fj', 'fiji', '斐濟'] },
  { id: 198, iso: 'ws', name: '萨摩亚', eng: 'Samoa', dial: '685', aliases: ['ws', 'samoa'] },
  { id: 199, iso: 'mt', name: '马耳他', eng: 'Malta', dial: '356', aliases: ['mt', 'malta'] },
  { id: 200, iso: 'li', name: '列支敦士登', eng: 'Liechtenstein', dial: '423', aliases: ['li', 'liechtenstein'] },
  { id: 201, iso: 'gi', name: '直布罗陀', eng: 'Gibraltar', dial: '350', aliases: ['gi', 'gibraltar'] },
  { id: 203, iso: 'xk', name: '科索沃', eng: 'Kosovo', dial: '383', aliases: ['xk', 'kosovo'] },
  { id: 204, iso: 'nu', name: '纽埃', eng: 'Niue', dial: '683', aliases: ['nu', 'niue'] },
];

export const ALL_COUNTRIES: readonly CuratedCountryMeta[] = [
  ...CURATED_COUNTRIES,
  ...EXTRA_COUNTRIES,
];

export const ALL_COUNTRY_BY_ID: Readonly<Record<number, CuratedCountryMeta>> = Object.fromEntries(
  ALL_COUNTRIES.map(item => [item.id, item]),
);

export function formatServiceName(code: string | null | undefined, fallback?: string | null): string {
  const c = (code ?? '').trim().toLowerCase();
  if (c === 'full') return '全业务';
  const meta = CURATED_SERVICE_BY_CODE[c];
  if (meta) return meta.name;
  return (fallback ?? '').trim() || (code ?? '').trim();
}

export function formatCountryName(countryId: number | null | undefined, fallback?: string | null): string {
  if (countryId !== null && countryId !== undefined) {
    const meta = ALL_COUNTRY_BY_ID[countryId];
    if (meta) return meta.name;
  }
  return (fallback ?? '').trim();
}

export function isCuratedCountry(countryId: number): boolean {
  return Boolean(CURATED_COUNTRY_BY_ID[countryId]);
}

// 仅保留常见平台（若当前目录包含历史已用业务也保留，避免旧记录丢失），并按最近使用 > 预设优先级排序。
export function buildCuratedServices(
  catalogServices: readonly HeroSmsService[],
  recentServices: readonly string[],
): HeroSmsService[] {
  const availableByCode = new Map<string, HeroSmsService>();
  for (const item of catalogServices) {
    const code = item.code.trim().toLowerCase();
    if (!code || availableByCode.has(code)) continue;
    availableByCode.set(code, { code, name: item.name.trim() || code });
  }

  const out: HeroSmsService[] = [];
  const added = new Set<string>();
  const hasRemote = availableByCode.size > 0;

  for (const meta of CURATED_SERVICES) {
    if (hasRemote && !availableByCode.has(meta.code)) continue;
    out.push({ code: meta.code, name: meta.name });
    added.add(meta.code);
  }

  // 若远端只返回了少量测试/自定义目录且都不在精选列表里，避免空列表。
  if (out.length === 0 && hasRemote) {
    for (const item of availableByCode.values()) {
      out.push(item);
      added.add(item.code);
    }
  }

  const recentRank = new Map<string, number>();
  recentServices.forEach((raw, idx) => {
    const code = raw.trim().toLowerCase();
    if (code && !recentRank.has(code)) recentRank.set(code, idx);
  });

  out.sort((a, b) => {
    const ra = recentRank.get(a.code) ?? Number.MAX_SAFE_INTEGER;
    const rb = recentRank.get(b.code) ?? Number.MAX_SAFE_INTEGER;
    if (ra !== rb) return ra - rb;
    const pa = CURATED_SERVICE_RANK[a.code] ?? Number.MAX_SAFE_INTEGER;
    const pb = CURATED_SERVICE_RANK[b.code] ?? Number.MAX_SAFE_INTEGER;
    return pa - pb;
  });

  return out;
}

// 按精准度排序搜索常见平台：完全匹配 > 前缀匹配 > 包含匹配，支持中英文别名。
export function filterAndRankServices(
  services: readonly HeroSmsService[],
  rawQuery: string,
): HeroSmsService[] {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return [...services];

  const scored: { service: HeroSmsService; score: number; index: number }[] = [];
  services.forEach((service, index) => {
    const meta = CURATED_SERVICE_BY_CODE[service.code.toLowerCase()];
    const terms = [
      service.name.toLowerCase(),
      service.code.toLowerCase(),
      ...(meta?.aliases ?? []),
    ];
    let best = Number.MAX_SAFE_INTEGER;
    for (const term of terms) {
      if (term === q) {
        best = Math.min(best, 0);
      } else if (term.startsWith(q)) {
        best = Math.min(best, 1);
      } else if (term.includes(q)) {
        best = Math.min(best, 2);
      }
    }
    if (best < Number.MAX_SAFE_INTEGER) {
      scored.push({ service, score: best, index });
    }
  });

  scored.sort((a, b) => (a.score - b.score) || (a.index - b.index));
  return scored.map(item => item.service);
}

export function matchesCountryQuery(
  countryId: number,
  countryName: string,
  countryEng: string,
  rawQuery: string,
): boolean {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return true;
  if (String(countryId) === q) return true;
  if (countryName.toLowerCase().includes(q) || countryEng.toLowerCase().includes(q)) return true;
  const meta = ALL_COUNTRY_BY_ID[countryId];
  if (!meta) return false;
  if (meta.name.toLowerCase().includes(q) || meta.eng.toLowerCase().includes(q) || meta.iso === q) return true;
  return meta.aliases.some(alias => alias.toLowerCase().includes(q));
}

const OPERATOR_LABELS: Readonly<Record<string, string>> = {
  any: '任意运营商',
  physic: '实体卡',
  at_t: 'AT&T',
  att: 'AT&T',
  tmobile: 'T-Mobile',
  verizon: 'Verizon',
  boost_mobile: 'Boost Mobile',
  cricket_wireless: 'Cricket Wireless',
  h2o_wireless: 'H2O Wireless',
  hello_mobile: 'Hello Mobile',
  lycamobile: 'Lycamobile',
  mint_mobile: 'Mint Mobile',
  ultra_mobile: 'Ultra Mobile',
  us_mobile: 'US Mobile',
  textnow: 'TextNow',
  virgin: 'Virgin Mobile',
  ee: 'EE',
  o2: 'O2',
  three: 'Three',
  vodafone: 'Vodafone',
  giffgaff: 'Giffgaff',
  lebara: 'Lebara',
  tesco: 'Tesco Mobile',
  orange: 'Orange',
  airtel: 'Airtel',
  cmlink: 'CMLink',
  truemove: 'TrueMove H',
  dtac: 'DTAC',
  ais: 'AIS',
  cat_mobile: 'CAT Mobile',
  my: 'My',
  docomo: 'Docomo',
  rakuten_mobile: 'Rakuten Mobile',
  softbank: 'SoftBank',
  au: 'au',
  smartone: 'SmarTone',
  csl_mobile: 'CSL Mobile',
  chinamobile: 'China Mobile',
  telcel: 'Telcel',
  movistar: 'Movistar',
  claro: 'Claro',
  entel: 'Entel',
  wom: 'WOM',
  vivo: 'Vivo',
  tim: 'TIM',
  surf: 'Surf',
  algartelecom: 'Algar Telecom',
  telkomsel: 'Telkomsel',
  indosat: 'Indosat',
  smartfren: 'Smartfren',
  axis: 'Axis',
  byu: 'by.U',
  telekom: 'Telekom',
  ortel_mobile: 'Ortel Mobile',
  a1: 'A1',
  lidl: 'Lidl Connect',
  kpn: 'KPN',
  odido: 'Odido',
  rogers: 'Rogers',
  bell: 'Bell',
  telus: 'Telus',
  fido: 'Fido',
  koodo: 'Koodo',
  chatrmobile: 'Chatr Mobile',
  singtel: 'Singtel',
  starhub: 'StarHub',
  m1: 'M1',
  unifi: 'Unifi',
  u_mobile: 'U Mobile',
  vinaphone: 'VinaPhone',
  vietnamobile: 'Vietnamobile',
  '019mobile': '019 Mobile',
  mts: 'MTS',
  beeline: 'Beeline',
  megafon: 'MegaFon',
  tele2: 'Tele2',
  yota: 'Yota',
  optus: 'Optus',
  telstra: 'Telstra',
  '2degree': '2degrees',
  one_nz: 'One NZ',
  skinny: 'Skinny',
  play: 'Play',
};

export function formatOperatorName(code: string | null | undefined): string {
  const cleaned = String(code ?? '').trim();
  if (!cleaned) return '任意运营商';
  const lower = cleaned.toLowerCase();
  const known = OPERATOR_LABELS[lower];
  if (known) return known;
  return cleaned
    .split(/[_-]+/u)
    .filter(Boolean)
    .map(part => (part.length <= 2 ? part.toUpperCase() : part[0]!.toUpperCase() + part.slice(1)))
    .join(' ');
}

// 过滤空值与 any，并将实体卡（physic）置顶，其余按展示名称字母序排列。
export function sortOperators(raw: readonly string[] | null | undefined): string[] {
  if (!Array.isArray(raw) || raw.length === 0) return [];
  const seen = new Set<string>();
  const list: string[] = [];
  for (const item of raw) {
    const cleaned = String(item ?? '').trim();
    if (!cleaned || cleaned.toLowerCase() === 'any') continue;
    const key = cleaned.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    list.push(cleaned);
  }
  list.sort((a, b) => {
    const aPhysic = a.toLowerCase() === 'physic';
    const bPhysic = b.toLowerCase() === 'physic';
    if (aPhysic !== bPhysic) return aPhysic ? -1 : 1;
    return formatOperatorName(a).localeCompare(formatOperatorName(b), 'en');
  });
  return list;
}
