/// <reference types="vite/client" />
import { describe, expect, it } from 'vitest';
import en from './en.json';
import es from './es.json';

type Tree = { [key: string]: string | Tree };
const flatten = (tree: Tree, prefix = ''): Record<string, string> => Object.assign({}, ...Object.entries(tree).map(([key, value]) =>
  typeof value === 'string' ? { [prefix + key]: value } : flatten(value, prefix + key + '.')));
const english = flatten(en as Tree), spanish = flatten(es as Tree);

const files = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });
const sources = Object.entries(files).filter(([file]) => !/\.test\.|test-utils/.test(file)).map(([, text]) => text).join('\n');
const sections = new Set(Object.keys(en));
const literals = [...sources.matchAll(/'([a-z][A-Za-z]+(?:\.[A-Za-z]+)+)'/g)].map(match => match[1]).filter(key => sections.has(key.split('.')[0]));
/** Prefixes that code completes at run time: 'tabs.changes.' + name. */
const prefixes = [...sources.matchAll(/['`]([a-z][A-Za-z]+\.[A-Za-z.]*)(?:' \+|\$\{)/g)].map(match => match[1])
  .concat([...sources.matchAll(/'([a-z][A-Za-z]+(?:\.[A-Za-z]+)+)' \+/g)].map(match => match[1]));

describe('dictionaries', () => {
  it('has the same keys and placeholders in every language', () => {
    expect(Object.keys(spanish).sort()).toEqual(Object.keys(english).sort());
    const holes = (text: string) => [...text.matchAll(/\{\w+\}/g)].map(String).sort();
    for (const key of Object.keys(english)) expect([key, holes(spanish[key])]).toEqual([key, holes(english[key])]);
  });
  it('defines every key the code names', () => {
    const complete = (key: string) => key in english || prefixes.includes(key);
    expect(literals.filter(key => !complete(key))).toEqual([]);
  });
  it('has no text that nothing shows', () => {
    const used = new Set(literals);
    expect(Object.keys(english).filter(key => !used.has(key) && !prefixes.some(prefix => key.startsWith(prefix)))).toEqual([]);
  });
});
