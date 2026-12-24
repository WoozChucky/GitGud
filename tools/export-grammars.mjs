// Writes Monaco's language definitions, its list of languages and the colours of
// its dark theme to crates/gud-highlight/grammars, from the copy of Monaco the
// web interface uses. Run it after every update of that copy:
//   node tools/export-grammars.mjs
// With --check it writes nothing and fails when the files are not up to date.
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, posix } from 'node:path';
import { fileURLToPath } from 'node:url';
import vm from 'node:vm';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const vendor = join(root, 'app/frontend/vendor');
const out = join(root, 'crates/gud-highlight/grammars');
// As the files say. The README may be ahead of them; then a test fails.
const version = readFileSync(join(vendor, 'monaco/min/vs/nls/lang/de.js'), 'utf8').match(/Version: (\d+\.\d+\.\d+)\(/)[1];

// --- Monaco's modules, without the editor ---

/** Stands for everything of the editor that no definition depends on. */
const anything = () => new Proxy(function () {}, { get: (_, key) => (key === Symbol.toPrimitive ? () => 0 : anything()), apply: anything, construct: anything });
const registered = [];
const factories = new Map();
const configurations = new Map();
const encountered = [];
const languages = {
  register: language => registered.push(language),
  registerTokensProviderFactory: (id, factory) => factories.set(id, factory),
  onLanguageEncountered: (_, callback) => encountered.push(callback),
  onLanguage: () => {},
  setLanguageConfiguration: (id, configuration) => configurations.set(id, configuration),
  IndentAction: { None: 0, Indent: 1, IndentOutdent: 2, Outdent: 3 },
};
const editor = new Proxy({}, { get: (_, key) => (key === 'languages' ? new Proxy(languages, { get: (own, name) => own[name] ?? anything() }) : anything()) });
const loaded = new Map();
function load(name) {
  if (/^vs\/editor-[\w-]+$/.test(name)) return editor;
  if (/^vs\/(\w+\.worker|lspLanguageFeatures|toggleHighContrast)-[\w-]+$/.test(name)) return anything();
  if (loaded.has(name)) return loaded.get(name);
  const exports = {};
  loaded.set(name, exports);
  const define = (_, dependencies, factory) => {
    if (typeof dependencies === 'function') [dependencies, factory] = [[], dependencies];
    const path = dependency => posix.join(posix.dirname(name), dependency);
    const require = (wanted, done, failed) => { try { done(...wanted.map(dependency => load(path(dependency)))); } catch (error) { failed(error); } };
    factory(...dependencies.map(dependency => (dependency === 'require' ? require : dependency === 'exports' ? exports : load(path(dependency)))));
  };
  const file = join(vendor, 'monaco/min', `${name}.js`);
  // In this realm, so that regular expressions and arrays are recognised below.
  vm.runInThisContext(`(function (define, window, setInterval) {${readFileSync(file, 'utf8')}\n})`, { filename: file })(define, { setInterval: () => 0 }, () => 0);
  return exports;
}
const vs = readdirSync(join(vendor, 'monaco/min/vs'));
const chunk = pattern => {
  const names = vs.filter(name => pattern.test(name));
  if (names.length !== 1) throw new Error(`Expected one file like ${pattern}, found ${names.length}`);
  return `vs/${names[0].slice(0, -3)}`;
};

languages.register({ id: 'plaintext', extensions: ['.txt'], aliases: ['Plain Text', 'text'], mimetypes: ['text/plain'] });
load('vs/basic-languages/monaco.contribution');
load('vs/language/json/monaco.contribution');
for (const callback of encountered) await callback();
load(chunk(/^jsonMode-/)).setupMode({ languageId: 'json', modeConfiguration: {}, onDidChange: () => {} });

// --- Definitions as JSON ---

/** Objects whose order has a meaning become lists of pairs. */
const ORDERED = new Set(['tokenizer', 'cases']);
function plain(value, key) {
  if (value instanceof RegExp) return { regex: value.source };
  if (Array.isArray(value)) return value.map(item => plain(item));
  if (typeof value === 'function') throw new Error(`A function in ${key}: the port has no such thing`);
  if (value === null || typeof value !== 'object') return value;
  const pairs = Object.entries(value).filter(([, item]) => item !== undefined).map(([name, item]) => [name, plain(item, name)]);
  return ORDERED.has(key) ? pairs : Object.fromEntries(pairs);
}
/** Monarch writes a rule's third element into its action. An action that two
 * rules share would then have to change for both. */
function checkShared(language, id) {
  const seen = new Set();
  for (const rules of Object.values(language.tokenizer)) for (const rule of rules) {
    if (!Array.isArray(rule) || typeof rule[1] !== 'object') continue;
    if (seen.has(rule[1]) && rule.length > 2) throw new Error(`${id}: two rules share an action`);
    seen.add(rule[1]);
  }
}

const files = new Map();
const list = [];
const byText = new Map();
for (const { id, extensions = [], aliases = [], mimetypes = [] } of registered) {
  let grammar = null;
  if (factories.has(id)) {
    const language = await factories.get(id).create();
    checkShared(language, id);
    const { start = Object.keys(language.tokenizer)[0], tokenPostfix = `.${id}`, ...rest } = plain(language);
    // The compiler of the original adds the language's own name here; `c` and `cpp` share one definition.
    delete rest.languageId;
    const text = JSON.stringify({ start, tokenPostfix, ...rest });
    grammar = byText.get(text) ?? id;
    byText.set(text, grammar);
    files.set(`${grammar}.json`, `${text}\n`);
  }
  const conf = configurations.get(id) ?? {};
  list.push({
    id, grammar, extensions,
    names: [...new Set([id, ...aliases].map(name => name.toLowerCase()))],
    mimes: mimetypes.length ? mimetypes : [`text/x-${id}`],
    brackets: (conf.colorizedBracketPairs ?? conf.brackets ?? []).map(([open, close]) => [open, close]),
  });
}
files.set('languages.json', `{"monaco":${JSON.stringify(version)},"languages":[\n${list.map(item => JSON.stringify(item)).join(',\n')}\n]}\n`);

// --- The theme: the rules of `vs-dark`, which GitGud's own theme adds nothing to ---

const source = readFileSync(join(vendor, 'monaco/min', `${chunk(/^editor-/)}.js`), 'utf8');
const rules = source.match(/base:"vs-dark",inherit:!1,rules:(\[(?:\{[^{}[\]]*\},?)+\])/);
if (!rules) throw new Error('The rules of vs-dark are not where they were');
files.set('theme.json', `[\n${vm.runInThisContext(`(${rules[1]})`).map(rule => JSON.stringify(rule)).join(',\n')}\n]\n`);

// --- Write or compare ---

if (process.argv.includes('--check')) {
  const stale = [...files].filter(([name, text]) => !existsSync(join(out, name)) || readFileSync(join(out, name), 'utf8') !== text).map(([name]) => name);
  stale.push(...readdirSync(out).filter(name => name.endsWith('.json') && !files.has(name)));
  if (stale.length) {
    console.error(`Not what Monaco ${version} has: ${stale.join(', ')}. Run node tools/export-grammars.mjs`);
    process.exit(1);
  }
  console.log(`${files.size} files, all from Monaco ${version}`);
} else {
  mkdirSync(out, { recursive: true });
  for (const name of readdirSync(out)) if (name.endsWith('.json') && !files.has(name)) rmSync(join(out, name));
  for (const [name, text] of files) writeFileSync(join(out, name), text);
  console.log(`Monaco ${version}: ${registered.length} languages, ${files.size - 2} grammars`);
}
