// Typecheck and bundle first (integration scripts load the built bundle), then
// run Vitest and every tools/test-*.cjs script side by side.
import { spawn } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { availableParallelism } from 'node:os';

function run(name, args) {
  return new Promise(resolve => {
    const child = spawn(process.execPath, args, { stdio: ['ignore', 'pipe', 'pipe'] });
    let output = '';
    child.stdout.on('data', chunk => { output += chunk; });
    child.stderr.on('data', chunk => { output += chunk; });
    child.on('close', code => {
      console.log(`${code === 0 ? 'ok  ' : 'FAIL'} ${name}`);
      if (code !== 0) console.log(output);
      resolve(code === 0);
    });
  });
}

const built = await Promise.all([
  run('typecheck', ['node_modules/typescript/bin/tsc', '--noEmit']),
  run('bundle', ['node_modules/vite/bin/vite.js', 'build']),
]);
if (built.includes(false)) process.exit(1);

const queue = readdirSync('tools').filter(file => /^test-.*\.cjs$/.test(file)).map(file => [file, ['tools/' + file]]);
queue.unshift(['vitest', ['node_modules/vitest/vitest.mjs', 'run']]);
let failed = 0;
// Leave headroom: Vitest starts workers of its own.
const lanes = Math.max(2, Math.min(6, Math.floor(availableParallelism() / 2)));
await Promise.all(Array.from({ length: lanes }, async () => {
  for (let next; (next = queue.shift());) if (!await run(...next)) failed++;
}));
if (failed) { console.log(`${failed} failed`); process.exit(1); }
