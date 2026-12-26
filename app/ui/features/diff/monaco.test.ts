import { expect, it, vi } from 'vitest';
import { loadMonaco, withoutChecks, type Services } from './monaco';

const files = import.meta.glob<string>('../../../frontend/vendor/monaco/min/vs/monaco.contribution-*.js', { query: '?raw', import: 'default', eager: true });

/** The settings of the languages from the Monaco that ships, without its editor. */
function shipped(): Services {
  const anything = (): unknown => new Proxy(function () {}, { get: (_, key) => (key === Symbol.toPrimitive ? () => 0 : anything()), apply: anything, construct: anything as () => object });
  const services: Record<string, unknown> = {};
  for (const source of Object.values(files)) {
    const exports: { register?: object } = {};
    const define = (needs: string[], factory: (...given: unknown[]) => void) => factory(...needs.map(name => (name === 'exports' ? exports : anything())));
    new Function('define', source)((name: unknown, needs: unknown, factory: unknown) =>
      (typeof name === 'string' ? define(needs as string[], factory as () => void) : define(name as string[], needs as () => void)));
    for (const language of ['typescript', 'json', 'css', 'html']) {
      if (exports.register && `${language}Defaults` in exports.register) services[language] = exports.register;
    }
  }
  return services as unknown as Services;
}

it('switches off the checks of all languages and nothing else a reader has', () => {
  const services = shipped();
  const all = () => [services.typescript, services.json, services.css].flatMap(group => Object.entries(group))
    .filter(([name]) => name.endsWith('Defaults')).map(([name, service]) => ({ name, parts: { ...(service as { modeConfiguration: object }).modeConfiguration } as Record<string, boolean> }));
  const before = all();
  expect(before.map(({ name }) => name).sort()).toEqual(['cssDefaults', 'javascriptDefaults', 'jsonDefaults', 'lessDefaults', 'scssDefaults', 'typescriptDefaults']);
  expect(before.every(({ parts }) => parts.diagnostics && parts.hovers && parts.documentSymbols)).toBe(true);
  withoutChecks(services);
  const off = (name: string) => (/script/.test(name) ? { diagnostics: false, inlayHints: false } : { diagnostics: false });
  expect(all()).toEqual(before.map(({ name, parts }) => ({ name, parts: { ...parts, ...off(name) } })));
});

it('does that before anybody gets the editor', async () => {
  const services = shipped();
  const script = {} as { onload: () => void };
  const load = Object.assign((_: string[], done: () => void) => done(), { config: () => {} });
  vi.stubGlobal('window', { require: load, monaco: { ...services, editor: { defineTheme: () => {}, setTheme: () => {} } } });
  vi.stubGlobal('document', { createElement: () => script, head: { appendChild: () => script.onload() } });
  vi.stubGlobal('getComputedStyle', () => ({ getPropertyValue: () => '' }));
  try {
    const { typescript, json, css } = await loadMonaco();
    for (const service of [typescript.typescriptDefaults, typescript.javascriptDefaults, json.jsonDefaults, css.cssDefaults]) {
      expect(service.modeConfiguration.diagnostics).toBe(false);
    }
  } finally {
    vi.unstubAllGlobals();
  }
});
