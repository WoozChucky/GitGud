/// <reference types="vite/client" />
import { afterEach, describe, expect, it, vi } from 'vitest';
import cases from './cases.json';
import en from './en.json';
import es from './es.json';
import ptPT from './pt-PT.json';
import { App } from '../app/app';
import { fakeBackend } from '../app/fake-backend';
import { LANGUAGES, resolveLocale, translator } from '../app/i18n';

type Tree = { [key: string]: string | Tree };
const flatten = (tree: Tree, prefix = ''): Record<string, string> => Object.assign({}, ...Object.entries(tree).map(([key, value]) =>
  typeof value === 'string' ? { [prefix + key]: value } : flatten(value, prefix + key + '.')));
const english = flatten(en as Tree);
const translations = { es: flatten(es as Tree), 'pt-PT': flatten(ptPT as Tree) };

const files = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });
const sources = Object.entries(files).filter(([file]) => !/\.test\.|test-utils/.test(file)).map(([, text]) => text).join('\n');
const sections = new Set(Object.keys(en));
const literals = [...sources.matchAll(/'([a-z][A-Za-z]+(?:\.[A-Za-z]+)+)'/g)].map(match => match[1]).filter(key => sections.has(key.split('.')[0]));
/** What Windows shows before there is a page. */
const early = import.meta.glob<string>('../../../crates/gud-app/src/lifecycle/message.rs', { query: '?raw', import: 'default', eager: true });
literals.push(...Object.values(early).flatMap(text => [...text.matchAll(/\bt\("([^"]+)"\)/g)].map(match => match[1])));
/** Prefixes that code completes at run time: 'tabs.changes.' + name. */
const prefixes = [...sources.matchAll(/['`]([a-z][A-Za-z]+\.[A-Za-z.]*)(?:' \+|\$\{)/g)].map(match => match[1])
  .concat([...sources.matchAll(/'([a-z][A-Za-z]+(?:\.[A-Za-z]+)+)' \+/g)].map(match => match[1]));

/** The native interface writes each key as a whole, in a call of
 * t("…") or .with("…"). Any other text with a dot in it, like
 * "settings.toml", is no key. */
const nativeKeys = (rust: string) => [...rust.matchAll(/(?<![\w!])t\(\s*"([^"\\]*)"|\.with\(\s*"(\w+(?:\.\w+)+)"/g)].map(match => match[1] ?? match[2]);
const nativeFiles = import.meta.glob<string>(['../../native/src/**/*.rs', '../../../crates/gud-ui-core/src/**/*.rs'], { query: '?raw', import: 'default', eager: true });
const native = Object.values(nativeFiles).flatMap(nativeKeys);

const undefinedKeys = (native: string[]) => literals.filter(key => !(key in english || prefixes.includes(key))).concat(native.filter(key => !(key in english)));
const unusedKeys = (native: string[], keys = Object.keys(english)) => {
  const used = new Set([...literals, ...native]);
  return keys.filter(key => !used.has(key) && !prefixes.some(prefix => key.startsWith(prefix)));
};

describe('dictionaries', () => {
  it.each(Object.entries(translations))('has the same keys and placeholders in %s', (_, texts) => {
    expect(Object.keys(texts).sort()).toEqual(Object.keys(english).sort());
    const holes = (text: string) => [...text.matchAll(/\{\w+\}/g)].map(String).sort();
    for (const key of Object.keys(english)) expect([key, holes(texts[key])]).toEqual([key, holes(english[key])]);
  });
  it('offers every language, and follows the one of the system', () => {
    expect(Object.keys(LANGUAGES)).toEqual(['en', ...Object.keys(translations)]);
    expect(['pt-PT', 'pt-BR', 'pt', 'es-MX', 'en-GB', 'de-DE', ''].map(system => resolveLocale(null, system))).toEqual(['pt-PT', 'pt-PT', 'pt-PT', 'es', 'en', 'en', 'en']);
    expect([resolveLocale('pt-PT', 'en-US'), resolveLocale('xx', 'es-ES')]).toEqual(['pt-PT', 'es']);
    expect(translator('pt-PT')('common.save')).toBe('Guardar');
  });
  it('defines every key the code names', () => {
    expect(undefinedKeys(native)).toEqual([]);
  });
  it('has no text that nothing shows', () => {
    expect(unusedKeys(native)).toEqual([]);
  });
  it('sees which texts the native interface shows', () => {
    const rust = `
      let title = t("native.title");
      button(cx.t("native.save"), t_with("native.other", &[]));
      let text = t(
          "native.long", &[("n", &5)],
      );
      let named = texts(cx).with("native.named", &[("name", &name)]);
      open("settings.toml"); print!("native.printed"); assert("native.asserted"); format!("t(native.quoted)"); let key = "native.key";
      start("native.started"); t(key);`;
    expect(nativeKeys(rust)).toEqual(['native.title', 'native.save', 'native.long', 'native.named']);
    expect(undefinedKeys(['common.save', 'native.title'])).toEqual(['native.title']);
    expect(unusedKeys(nativeKeys(rust), ['common.save', 'native.long', 'native.key', 'settings.toml'])).toEqual(['native.key', 'settings.toml']);
  });
});

describe('cases shared with the native interface', () => {
  afterEach(() => { vi.useRealTimers(); });

  it.each(cases.locales)('follows $saved and the system in $system with $locale', ({ saved, system, locale }) => {
    expect(resolveLocale(saved, system)).toBe(locale);
  });
  it.each(cases.texts)('says $key in $locale with $vars', ({ locale, key, vars, text }) => {
    const missing = vi.spyOn(console, 'warn').mockImplementation(() => {});
    expect(translator(locale)(key, vars)).toBe(text);
    missing.mockRestore();
  });
  it.each(cases.ago)('tells a time $seconds seconds ago in $locale', ({ locale, seconds, text }) => {
    vi.useFakeTimers({ now: new Date('2025-12-24T00:00:00Z') });
    const app = new App(fakeBackend().backend);
    Object.assign(app, { translate: translator(locale) });
    const then = Date.now() / 1000 - seconds;
    expect(app.formatTime(then)).toBe(text ?? new Date(then * 1000).toLocaleDateString());
  });
});
