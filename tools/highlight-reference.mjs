// Asks the real Monaco, in a headless Edge, how it colours texts. The tests of
// crates/gud-highlight compare with its answers.
//   node tools/highlight-reference.mjs                         again for the texts in tests/reference, after an update of Monaco
//   node tools/highlight-reference.mjs add <folder>            the same, with the texts in <folder>/<language>/ added or replaced
//   node tools/highlight-reference.mjs corpus <in> <out>       for any [{ language, name, text }]
// The last one is for comparisons too large to commit: run the ignored test
// `a_large_corpus` with GUD_HIGHLIGHT_CORPUS set to the written file.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const vendor = join(root, 'app/frontend/vendor/monaco/min');
const folder = join(root, 'crates/gud-highlight/tests/reference');
// As the files say; a test compares it with the version that is in use.
const version = readFileSync(join(vendor, 'vs/nls/lang/de.js'), 'utf8').match(/Version: (\d+\.\d+\.\d+)\(/)[1];
const EDGE = process.env.EDGE ?? 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';

/** Runs in the page. Lines are given one at a time, as the editor does it: a
 * line that Monaco fails on is plain and leaves the state as it was. */
async function prepare() {
  const load = names => new Promise((done, failed) => globalThis.require(names, (...modules) => done(modules), failed));
  globalThis.require.config({ paths: { vs: '/vs' } });
  await load(['vs/editor/editor.main']);
  // As in app/ui/features/diff/monaco.ts.
  monaco.editor.defineTheme('gud-dark', { base: 'vs-dark', inherit: true, rules: [], colors: { 'editor.background': '#1c1e23', 'editorGutter.background': '#1c1e23', 'diffEditor.background': '#1c1e23' } });
  monaco.editor.setTheme('gud-dark');
  const chunk = performance.getEntriesByType('resource').map(({ name }) => name.match(/\/(vs\/editor-[\w-]+)\.js$/)?.[1]).find(Boolean);
  const [{ TokenizationRegistry, TokenMetadata }] = await load([chunk]);
  // JSON brings its colours only once a JSON file is open; a fence in Markdown alone does not ask for them.
  monaco.editor.createModel('{}', 'json').dispose();
  const languages = monaco.languages.getLanguages();
  for (const { id } of languages) {
    if (id === 'plaintext') continue;
    for (let i = 0; i < 200 && !(await TokenizationRegistry.getOrCreate(id)); i++) await new Promise(done => setTimeout(done, 25));
    if (!TokenizationRegistry.get(id)) throw new Error(`No colours for ${id}`);
  }
  globalThis.languages = languages.map(({ id, extensions = [] }) => ({ id, extensions }));
  globalThis.tokens = texts => {
    const names = new Map();
    const styles = {};
    const colours = TokenizationRegistry.getColorMap();
    const files = texts.map(({ language, text }) => {
      const support = TokenizationRegistry.get(language);
      let state = support.getInitialState();
      return text.split('\n').map(line => {
        let result, encoded;
        try {
          result = support.tokenize(line, true, state);
          encoded = support.tokenizeEncoded(line, true, state);
        } catch { return null; }
        state = result.endState;
        const list = [];
        for (const { offset, type } of result.tokens) {
          if (!names.has(type)) names.set(type, names.size);
          list.push(offset, names.get(type));
          if (offset >= line.length) continue;
          let at = 0;
          while (at + 2 < encoded.tokens.length && encoded.tokens[at + 2] <= offset) at += 2;
          const metadata = encoded.tokens[at + 1];
          const style = `${colours[TokenMetadata.getForeground(metadata)]}/${TokenMetadata.getFontStyle(metadata)}`;
          // Tokens may share an offset in JSON; then the last one is seen.
          if (result.tokens.filter(other => other.offset === offset).length > 1) continue;
          if ((styles[type] ??= style) !== style) throw new Error(`${type} is ${styles[type]} and ${style}`);
        }
        return list;
      });
    });
    return { names: [...names.keys()], files, styles };
  };
}

async function withMonaco(use) {
  const server = createServer((request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    if (path === '/') return response.setHeader('content-type', 'text/html').end('<!doctype html><meta charset="utf-8"><script src="/vs/loader.js"></script>');
    const file = join(vendor, path);
    if (path.includes('..') || !existsSync(file)) return response.writeHead(404).end();
    response.setHeader('content-type', path.endsWith('.css') ? 'text/css' : 'text/javascript');
    response.end(readFileSync(file));
  });
  await new Promise(done => server.listen(0, '127.0.0.1', done));
  const profile = mkdtempSync(join(process.env.GUD_SCRATCH ?? tmpdir(), 'highlight-edge-'));
  const edge = spawn(EDGE, ['--headless=new', '--no-first-run', '--disable-extensions', '--remote-debugging-port=0', `--user-data-dir=${profile}`, 'about:blank'], { stdio: 'ignore' });
  const closed = new Promise(done => edge.once('exit', done));
  let socket;
  try {
    const portFile = join(profile, 'DevToolsActivePort');
    let port;
    for (let i = 0; i < 100 && !port; i++) {
      await new Promise(done => setTimeout(done, 200));
      port = existsSync(portFile) && readFileSync(portFile, 'utf8').split('\n')[0];
    }
    if (!port) throw new Error('Edge did not start');
    const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find(({ type }) => type === 'page');
    socket = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((done, failed) => { socket.onopen = done; socket.onerror = failed; });
    const waiting = new Map();
    let loaded;
    const load = new Promise(done => { loaded = done; });
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.method === 'Page.loadEventFired') loaded();
      waiting.get(message.id)?.(message);
      waiting.delete(message.id);
    };
    let last = 0;
    const send = (method, params = {}) => new Promise(done => { waiting.set(++last, done); socket.send(JSON.stringify({ id: last, method, params })); });
    const evaluate = async expression => {
      const { result, error } = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (error || result.exceptionDetails) throw new Error(JSON.stringify(error ?? result.exceptionDetails));
      return result.result.value;
    };
    await send('Page.enable');
    await send('Page.navigate', { url: `http://127.0.0.1:${server.address().port}/` });
    await load;
    await evaluate(`(${prepare})()`);
    return await use(evaluate);
  } finally {
    socket?.send(JSON.stringify({ id: 0, method: 'Browser.close' }));
    const timer = setTimeout(() => edge.kill(), 5000);
    await closed;
    clearTimeout(timer);
    server.close();
    server.closeAllConnections();
    rmSync(profile, { recursive: true, force: true, maxRetries: 20, retryDelay: 200 });
  }
}

/** One text per line, so that changes can be read. */
const write = (file, { language, names, files }) => writeFileSync(file, `{"language":${JSON.stringify(language)},"names":${JSON.stringify(names)},"files":[\n${files
  .map(({ name, lines }) => `{"name":${JSON.stringify(name)},"lines":[\n${lines.map(line => JSON.stringify(line)).join(',\n')}\n]}`).join(',\n')}\n]}\n`);
const answer = (texts, { names, files }) => ({ names, files: texts.map(({ name, text }, i) => ({ name, lines: text.split('\n').map((line, n) => [line, files[i][n]]) })) });

const [command, ...rest] = process.argv.slice(2);
if (command === 'corpus') {
  const texts = JSON.parse(readFileSync(rest[0], 'utf8'));
  await withMonaco(async evaluate => {
    const out = [];
    for (const language of new Set(texts.map(text => text.language))) {
      const own = texts.filter(text => text.language === language);
      // In parts: the answer comes as one message.
      for (let i = 0; i < own.length; i += 20) {
        const part = own.slice(i, i + 20);
        out.push(JSON.stringify({ language, ...answer(part, await evaluate(`tokens(${JSON.stringify(part)})`)) }));
      }
    }
    writeFileSync(rest[1], `[\n${out.join(',\n')}\n]\n`);
  });
} else {
  mkdirSync(folder, { recursive: true });
  const texts = new Map();
  for (const file of readdirSync(folder)) {
    if (file === 'monaco.json') continue;
    const { language, files } = JSON.parse(readFileSync(join(folder, file), 'utf8'));
    texts.set(language, files.map(({ name, lines }) => ({ language, name, text: lines.map(([line]) => line).join('\n') })));
  }
  if (command === 'add') {
    for (const language of readdirSync(rest[0])) {
      const own = new Map((texts.get(language) ?? []).map(text => [text.name, text]));
      for (const name of readdirSync(join(rest[0], language))) {
        const text = readFileSync(join(rest[0], language, name), 'utf8').replaceAll('\r\n', '\n').replace(/\n$/, '');
        own.set(name, { language, name, text });
      }
      texts.set(language, [...own.values()]);
    }
  } else if (command) throw new Error(`Unknown: ${command}`);
  await withMonaco(async evaluate => {
    const styles = {};
    for (const [language, own] of texts) {
      const result = await evaluate(`tokens(${JSON.stringify(own)})`);
      Object.assign(styles, result.styles);
      write(join(folder, `${language}.json`), { language, ...answer(own, result) });
    }
    const list = (await evaluate('languages')).map(language => JSON.stringify(language)).join(',\n');
    const seen = Object.keys(styles).sort().map(name => `${JSON.stringify(name)}:${JSON.stringify(styles[name])}`).join(',\n');
    writeFileSync(join(folder, 'monaco.json'), `{"version":${JSON.stringify(version)},"languages":[\n${list}\n],"styles":{\n${seen}\n}}\n`);
  });
  console.log(`${texts.size} languages, ${[...texts.values()].flat().length} texts`);
}
