const loaders: Readonly<Record<string, () => Promise<Readonly<Record<string, string>>>>> = {
  en: () => import('./english.js').then(m => m.english),
  de: () => import('./locales/de.json').then(m => m.default),
  es: () => import('./locales/es.json').then(m => m.default),
  fr: () => import('./locales/fr.json').then(m => m.default),
  ja: () => import('./locales/ja.json').then(m => m.default),
  ko: () => import('./locales/ko.json').then(m => m.default),
  'pt-BR': () => import('./locales/pt-BR.json').then(m => m.default),
  'zh-TW': () => import('./locales/zh-TW.json').then(m => m.default),
};

const loaded: Record<string, Readonly<Record<string, string>>> = {};
const inflight = new Map<string, Promise<void>>();

export const editionDictionaries: Readonly<Record<string, Readonly<Record<string, string>>>> = loaded;

export function loadEditionDictionary(language: string): Promise<void> {
  if (language === 'zh-CN' || loaded[language]) return Promise.resolve();
  const loader = loaders[language];
  if (!loader) return Promise.resolve();
  const existing = inflight.get(language);
  if (existing) return existing;
  const task = loader().then(dict => {
    loaded[language] = dict;
  }).finally(() => {
    inflight.delete(language);
  });
  inflight.set(language, task);
  return task;
}
