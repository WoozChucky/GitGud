import en from '../i18n/en.json';
import es from '../i18n/es.json';
import ptPT from '../i18n/pt-PT.json';
import type { Translate } from '../shared/shell';

type Dictionary = { [key: string]: string | Dictionary };
const DICTIONARIES: Record<string, Dictionary> = { en, es, 'pt-PT': ptPT };
/** Named in their own language, for whoever cannot read the current one. */
export const LANGUAGES: Record<string, string> = { en: 'English', es: 'Español', 'pt-PT': 'Português (Portugal)' };

/** The saved locale, else the system language when shipped, else English. */
export function resolveLocale(saved: string | null, system = navigator.language): string {
  if (saved && saved in DICTIONARIES) return saved;
  const language = (code: string) => code.toLowerCase().split('-')[0];
  return Object.keys(DICTIONARIES).find(code => language(code) === language(system ?? '')) ?? 'en';
}

function lookup(dictionary: Dictionary, key: string): string | undefined {
  let current: string | Dictionary | undefined = dictionary;
  for (const part of key.split('.')) {
    if (typeof current !== 'object') return undefined;
    current = current[part];
  }
  return typeof current === 'string' ? current : undefined;
}

/** A missing key shows up as itself: visible, but never a crash. */
export function translator(locale: string): Translate {
  return (key, vars) => {
    const text = lookup(DICTIONARIES[locale] ?? en, key) ?? lookup(en, key);
    if (text === undefined) {
      console.warn(`i18n: missing key "${key}" (locale ${locale})`);
      return key;
    }
    return vars ? text.replace(/\{(\w+)\}/g, (match, name) => name in vars ? String(vars[name]) : match) : text;
  };
}
