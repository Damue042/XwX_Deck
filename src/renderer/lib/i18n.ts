import { editionDictionaries, loadEditionDictionary } from '@/edition/locales';
import { storageKeys } from '../../shared/edition';
import * as React from 'react';

export const LANGUAGES = [
  { id: 'zh-CN', name: '简体中文' }, { id: 'zh-TW', name: '繁體中文' },
  { id: 'en', name: 'English' }, { id: 'ja', name: '日本語' },
  { id: 'ko', name: '한국어' }, { id: 'fr', name: 'Français' },
  { id: 'de', name: 'Deutsch' }, { id: 'es', name: 'Español' },
  { id: 'pt-BR', name: 'Português (Brasil)' },
] as const;
export type Language = typeof LANGUAGES[number]['id'];
export function isLanguage(value: unknown): value is Language { return LANGUAGES.some(item => item.id === value); }

const localeLoaders: Partial<Record<Language, () => Promise<Readonly<Record<string, string>>>>> = {
  en: () => import('./locales/en.js').then(m => m.english),
  'zh-TW': () => import('./locales/zh-TW.json').then(m => m.default),
  ja: () => import('./locales/ja.json').then(m => m.default),
  ko: () => import('./locales/ko.json').then(m => m.default),
  fr: () => import('./locales/fr.json').then(m => m.default),
  de: () => import('./locales/de.json').then(m => m.default),
  es: () => import('./locales/es.json').then(m => m.default),
  'pt-BR': () => import('./locales/pt-BR.json').then(m => m.default),
};
const dictionaries: Partial<Record<Language, Readonly<Record<string, string>>>> = {};
const inflight = new Map<Language, Promise<void>>();
const storageKey = storageKeys.language;
const listeners = new Set<() => void>();
let revision = 0;

function notifyListeners(): void {
  revision += 1;
  for (const notify of listeners) notify();
}

function loadLocaleChunk(target: Language): Promise<void> {
  if (target === 'zh-CN' || dictionaries[target]) return Promise.resolve();
  const loader = localeLoaders[target];
  if (!loader) return Promise.resolve();
  const existing = inflight.get(target);
  if (existing) return existing;
  const task = loader().then(dict => {
    dictionaries[target] = dict;
  }).finally(() => {
    inflight.delete(target);
  });
  inflight.set(target, task);
  return task;
}

/** Lazy-load only the active language's dictionary (0 KB for zh-CN). */
export async function loadLanguage(target: Language): Promise<void> {
  if (target === 'zh-CN') return;
  const hadTarget = !!dictionaries[target] && !!editionDictionaries[target];
  const tasks: Promise<void>[] = [loadLocaleChunk(target), loadEditionDictionary(target)];
  if (target !== 'en') {
    tasks.push(loadLocaleChunk('en'), loadEditionDictionary('en'));
  }
  await Promise.all(tasks);
  if (!hadTarget && language === target) notifyListeners();
}

export function systemLanguage(languages: readonly string[] = typeof navigator === 'undefined' ? [] : navigator.languages ?? []): Language {
  for (const locale of languages.length ? languages : [typeof navigator === 'undefined' ? 'en' : navigator.language]) {
    const tag = locale.trim().split('.')[0].toLowerCase().replaceAll('_', '-');
    if (tag.startsWith('zh')) return tag.includes('hans') ? 'zh-CN' : /hant|\b(tw|hk|mo)\b/.test(tag) ? 'zh-TW' : 'zh-CN';
    if (tag.startsWith('pt')) return 'pt-BR';
    const base = tag.split('-')[0];
    if (isLanguage(base)) return base;
  }
  return 'en';
}
let language: Language = typeof document === 'undefined' ? 'zh-CN' : systemLanguage();
try { const hint = localStorage.getItem(storageKey); if (isLanguage(hint)) language = hint; } catch { /* Runtime settings remain authoritative. */ }
// Shared browser helpers and assistive technology read the DOM language even
// before the native settings snapshot arrives.
if (typeof document !== 'undefined') document.documentElement.lang = language;
let locallyChosen = false;
export function getLanguage(): Language { return language; }
export function applyLanguage(next: Language): void {
  language = next;
  if (typeof document !== 'undefined') document.documentElement.lang = next;
  try { localStorage.setItem(storageKey, next); } catch { /* No storage must not block switching. */ }
  notifyListeners();
  if (next !== 'zh-CN' && (!dictionaries[next] || !editionDictionaries[next])) {
    void loadLanguage(next).catch(() => undefined);
  }
}
export function restoreLanguage(saved: Language | undefined): void {
  if (!locallyChosen) applyLanguage(isLanguage(saved) ? saved : systemLanguage());
}
/** Explicit choices persist in native settings; local storage is an early paint hint. */
export async function changeLanguage(next: Language, persist: (next: Language) => Promise<unknown>): Promise<void> {
  const before = language;
  locallyChosen = true;
  await loadLanguage(next).catch(() => undefined);
  applyLanguage(next);
  try { await persist(next); }
  catch (error) { applyLanguage(before); throw error; }
}
function subscribe(listener: () => void): () => void { listeners.add(listener); return () => listeners.delete(listener); }
function getSnapshot(): string { return `${language}:${revision}`; }
export function useLanguage(): Language { React.useSyncExternalStore(subscribe, getSnapshot); return language; }
/** Translate product copy only, never model IDs, configuration names or credentials. */
export function t(message: string, ...values: readonly unknown[]): string {
  const template = language === 'zh-CN' ? message : dictionaries[language]?.[message] ?? editionDictionaries[language]?.[message] ?? dictionaries.en?.[message] ?? editionDictionaries.en?.[message] ?? message;
  return template.replace(/\{(\d+)\}/g, (match, index: string) => Number(index) < values.length ? String(values[Number(index)]) : match);
}
