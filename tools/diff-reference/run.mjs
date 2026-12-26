// Lets the Monaco that GitGud ships compare the pairs of collect.mjs, in a
// headless Edge, and writes what it finds next to them for the tests of gud-diff.
// Run this after every Monaco update:
//
//   node tools/diff-reference/run.mjs
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, normalize } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { OUT, ROOT, readPairs } from './files.mjs';
import { searches, texts } from './searches.mjs';

const VENDOR = join(ROOT, 'app/frontend/vendor');
const [, version] = readFileSync(join(VENDOR, 'README.md'), 'utf8').match(/`monaco-editor` \| ([\d.]+) \|/);
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.ttf': 'font/ttf' };

function serve() {
  const server = createServer((request, response) => {
    const path = decodeURIComponent(new URL(request.url, 'http://localhost').pathname);
    const file = path.startsWith('/vs/') ? join(VENDOR, 'monaco/min', normalize(path)) : path === '/' ? join(ROOT, 'tools/diff-reference/page.html') : null;
    if (!file || !existsSync(file)) return response.writeHead(404).end();
    response.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' }).end(readFileSync(file));
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server)));
}

/** Starts Edge with a profile of its own and returns a way to run code in its page. */
async function open(url, profile) {
  const programs = [process.env['ProgramFiles(x86)'], process.env.ProgramFiles].map(folder => join(folder, 'Microsoft/Edge/Application/msedge.exe'));
  const edge = spawn(programs.find(existsSync), ['--headless=new', '--no-first-run', '--disable-extensions', '--remote-debugging-port=0', `--user-data-dir=${profile}`, '--window-size=1000,1400', url], { stdio: 'ignore' });
  const closed = new Promise(resolve => edge.once('exit', resolve));
  const port = join(profile, 'DevToolsActivePort');
  for (let tries = 0; !existsSync(port); tries++) {
    if (tries === 150) throw new Error('Edge did not start');
    await sleep(200);
  }
  const address = `http://127.0.0.1:${readFileSync(port, 'utf8').split('\n')[0]}`;
  let page;
  while (!page) { page = (await (await fetch(`${address}/json`)).json()).find(({ type, url: at }) => type === 'page' && at.startsWith(url)); if (!page) await sleep(200); }
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
  const waiting = new Map();
  let last = 0;
  socket.onmessage = ({ data }) => { const answer = JSON.parse(data); waiting.get(answer.id)?.(answer); waiting.delete(answer.id); };
  const send = (method, params) => new Promise(resolve => { waiting.set(++last, resolve); socket.send(JSON.stringify({ id: last, method, params })); });
  return {
    async run(expression) {
      const { result, error } = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (error || result.exceptionDetails) throw new Error(JSON.stringify(error ?? result.exceptionDetails));
      return result.result.value;
    },
    async close() { await Promise.race([send('Browser.close', {}), closed]); await closed; },
  };
}

const server = await serve();
const profile = mkdtempSync(join(tmpdir(), 'gitgud-diff-reference-'));
const page = await open(`http://127.0.0.1:${server.address().port}/`, profile);
try {
  while (!await page.run('window.ready === true')) await sleep(100);
  const pairs = readPairs();
  const results = [];
  for (const { name, ...sides } of pairs) {
    const result = await page.run(`compare(${JSON.stringify(sides)})`).catch(error => { throw new Error(`${name}: ${error.message}`); });
    results.push(JSON.stringify({ name, ...result }));
  }
  writeFileSync(join(OUT, 'monaco.jsonl'), `${JSON.stringify({ monaco: version })}\n${results.join('\n')}\n`);
  console.log(`${results.length} pairs compared by Monaco ${version}`);
  const found = [];
  for (const { text, query, regex, within } of searches) {
    // One result for each choice of case and whole words, if it is another one than without both.
    const results = {};
    for (const [name, options] of Object.entries({ any: {}, case: { case: true }, word: { word: true }, both: { case: true, word: true } })) {
      let matches = await page.run(`search(${JSON.stringify({ query, regex, within, ...options, text: texts[text] })})`).catch(error => { throw new Error(`${text}, ${query}: ${error.message}`); });
      // The start of a long list shows as well whether it is equal.
      if (matches.length > 60) matches = { count: matches.length, first: matches.slice(0, 40), last: matches.at(-1) };
      if (name === 'any' || JSON.stringify(matches) !== JSON.stringify(results.any)) results[name] = matches;
    }
    found.push(JSON.stringify({ text, query, regex, within, ...results }));
  }
  writeFileSync(join(OUT, 'searches.jsonl'), `${JSON.stringify({ monaco: version, texts })}\n${found.join('\n')}\n`);
  console.log(`${found.length} searches`);
} finally {
  await page.close();
  server.close();
  // Edge may still hold its files for a moment.
  rmSync(profile, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
}
