// Collects the file pairs that gud-diff is compared with Monaco on, and writes
// them to crates/gud-diff/tests/reference. They are committed, so this only has
// to run again to choose other files; run.mjs is what a new Monaco version needs.
//
//   node tools/diff-reference/collect.mjs
//
// Sources: this repository up to its release 0.1.4, crates that lie in two
// versions in the local Cargo cache, and cases written here by hand.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { OUT, pack, unpack } from './files.mjs';

const RELEASE = 'd46f294';
/** Name, older and newer version. All may be used under the MIT license. */
const CRATES = [
  ['base64', '0.21.7', '0.23.1'], ['bytes', '1.12.1', '1.12.2'], ['clap_builder', '4.6.7', '4.6.10'], ['derive_more', '0.99.20', '2.1.1'],
  ['digest', '0.10.7', '0.11.3'], ['either', '1.18.0', '1.19.0'], ['h2', '0.4.19', '0.4.21'], ['hashbrown', '0.15.5', '0.17.1'],
  ['heck', '0.4.1', '0.5.0'], ['http', '1.5.0', '1.6.0'], ['hyper', '1.11.1', '1.13.1'], ['indexmap', '1.9.3', '2.14.2'],
  ['itertools', '0.11.0', '0.14.0'], ['mio', '1.2.3', '1.2.6'], ['nix', '0.28.0', '0.32.0'],
  ['cc', '1.4.7', '1.15.0'], ['heapless', '0.8.0', '0.9.4'], ['convert_case', '0.4.0', '0.10.0'],
];
const registry = join(process.env.CARGO_HOME ?? join(homedir(), '.cargo'), 'registry/src');
const cache = readdirSync(registry).map(name => join(registry, name)).find(folder => existsSync(join(folder, 'bytes-1.12.1')));
if (!cache) throw new Error('The local Cargo cache does not have the crates named above');
const SKIP = /(^|\/)(vendor|Cargo\.lock|package-lock\.json|\.cargo_vcs_info\.json|Cargo\.toml)(\/|$)|\.(ico|png|gif|zip)$/;
const rank = name => createHash('sha1').update(name).digest('hex');
const lines = text => text.split('\n').length;

/** The pairs of `all` that fit, chosen by a hash of their name so that every kind of file has a chance. */
function choose(all, limits) {
  const chosen = [];
  let room = limits.total;
  for (const pair of all.sort((a, b) => rank(a.name) < rank(b.name) ? -1 : 1)) {
    const size = JSON.stringify(pack(pair)).length;
    if (chosen.length === limits.count) break;
    if (pair.old === pair.new || size > limits.each || size > room) continue;
    room -= size;
    chosen.push(pair);
  }
  return chosen;
}

function repository() {
  const git = (...args) => execFileSync('git', args, { encoding: 'utf8', maxBuffer: 1 << 28 });
  const pairs = [];
  let commit = '';
  for (const line of git('log', '--no-merges', '--name-status', '--diff-filter=M', '--format=commit %h', RELEASE).split('\n')) {
    if (line.startsWith('commit ')) commit = line.slice(7);
    const file = line.startsWith('M\t') ? line.slice(2) : '';
    if (file && !SKIP.test(file)) pairs.push({ name: `GitGud ${commit} ${file}`, old: git('show', `${commit}^:${file}`), new: git('show', `${commit}:${file}`) });
  }
  return pairs;
}

function crates() {
  const pairs = [];
  for (const [name, before, after] of CRATES) {
    const [a, b] = [before, after].map(version => join(cache, `${name}-${version}`));
    for (const file of readdirSync(a, { recursive: true }).map(file => file.replaceAll('\\', '/'))) {
      if (SKIP.test(file) || !/\.(rs|md|yml|toml|orig|txt)$/.test(file) || !existsSync(join(b, file))) continue;
      const [one, two] = [a, b].map(folder => readFileSync(join(folder, file)));
      if (one.equals(two) || one.includes('\ufffd') || two.includes('\ufffd')) continue;
      pairs.push({ name: `${name} ${before} ${after} ${file}`, old: one.toString(), new: two.toString() });
    }
  }
  return pairs;
}

function licenses(chosen) {
  const texts = CRATES.filter(([name, before]) => chosen.some(pair => pair.name.startsWith(`${name} ${before} `))).map(([name, before, after]) => {
    const folder = join(cache, `${name}-${after}`);
    const file = readdirSync(folder).filter(file => /^LICENSE(-MIT)?(\.md|\.txt)?$/i.test(file)).sort((x, y) => y.length - x.length)[0];
    return `${name} ${before} and ${after}\n\n${readFileSync(join(folder, file), 'utf8').replaceAll('\r', '').trim()}\n`;
  });
  return `Files of these crates are part of pairs.jsonl, to test with.\n\n${texts.join(`\n${'='.repeat(78)}\n\n`)}`;
}

/** What real files seldom have, and what the port can get wrong. */
function special() {
  const code = Array.from({ length: 40 }, (_, n) => `  const value${n} = compute(${n}, "text ${n * 7}");`);
  const text = code.join('\n') + '\n';
  const at = (index, line, from = code) => from.map((old, n) => n === index ? line : old).join('\n') + '\n';
  const long = Array.from({ length: 900 }, (_, n) => `function f${n}(a,b){return a*${n * 31 % 97}+b}`);
  const rows = Array.from({ length: 1790 }, (_, n) => n % 9 === 8 ? '' : n % 9 === 7 ? '}' : `${' '.repeat(n % 4)}row ${n * 7919 % 613} of ${n % 23}`);
  const moved = [...rows.slice(0, 300), 'new one', ...rows.slice(310, 900), ...rows.slice(1200, 1230), ...rows.slice(900).map((row, n) => n % 41 ? row : row + ' changed')];
  const sum = count => Array.from({ length: count }, (_, n) => `line ${n * 13 % 257}`).join('\n');
  const word = 'abcdefghijklmnopqrstuvwxyz0123456789';
  const cases = {
    'both empty': ['', ''],
    'new file': ['', text], 'new file, one line': ['', 'one'], 'new file, one blank line': ['', '\n'],
    'deleted file': [text, ''], 'deleted file, one line': ['one', ''],
    'identical': [text, text], 'one line identical': ['one', 'one'], 'one line changed': ['one two three', 'one 2 three'],
    'final newline removed': [text, text.slice(0, -1)], 'final newline added': [text.slice(0, -1), text],
    'final newline removed and last line changed': [text, at(39, 'last').slice(0, -1)],
    'CRLF to LF': [text.replaceAll('\n', '\r\n'), text], 'LF to CRLF': [text, text.replaceAll('\n', '\r\n')],
    'CRLF to LF and one change': [text.replaceAll('\n', '\r\n'), at(20, '  changed();')],
    'mixed line ends': ['a\r\nb\nc\rd\r\n\re\n', 'a\nb\r\nc\r\nD\r\r\ne'], 'only a CR at the end': ['a\nb', 'a\nb\r'], 'CR line ends': [text.replaceAll('\n', '\r'), at(3, 'x')],
    'byte order mark removed': ['\ufeff' + text, text], 'byte order mark only': ['\ufeff', ''], 'byte order mark within': ['a\n\ufeffb\n', 'a\nb\n'],
    'blanks: indented': [text, code.map(line => '  ' + line).join('\n') + '\n'], 'blanks: tabs for spaces': [text, text.replaceAll('  ', '\t')],
    'blanks: at the end': [text, at(5, code[5] + '   ')], 'blanks: at the end, removed': [at(5, code[5] + ' \t '), text], 'blanks: within': [text, at(5, code[5].replace(' = ', '  =  '))],
    'blanks: blank line gets blanks': ['a\n\nb\n', 'a\n   \nb\n'], 'blanks: lines added': [text, text.replaceAll('\n', '\n\n')], 'blanks: no-break space': ['a b\n', 'a\u00a0b\n'],
    'blanks: next line and byte order mark': ['a\n x\nb\n', 'a\n\u0085x\n\ufeffb\n'], 'blanks: only blanks': ['  \n\t\n', ' \n\n'],
    'only blank lines': ['\n\n\n\n', '\n\n'], 'first line removed': [text, code.slice(1).join('\n') + '\n'], 'first lines added': [text, '// one\n// two\n' + text],
    'last line removed': [text, code.slice(0, -1).join('\n') + '\n'], 'last line added': [text, text + 'end\n'], 'lines without end replaced': ['a\nb', 'c\nd\ne'],
    'everything replaced': [text, code.map((_, n) => `other(${n * n})`).join('\n') + '\n'],
    'gap of 5 unchanged at the start': [text, at(5, 'x')], 'gap of 6 unchanged at the start': [text, at(6, 'x')], 'gap of 7 unchanged at the start': [text, at(7, 'x')],
    'gap of 8 between': [text, at(19, 'y', at(10, 'x').split('\n').slice(0, -1))], 'gap of 9 between': [text, at(20, 'y', at(10, 'x').split('\n').slice(0, -1))],
    'gap of 5 unchanged at the end': [text.slice(0, -1), at(34, 'x').slice(0, -1)], 'gap of 6 unchanged at the end': [text.slice(0, -1), at(33, 'x').slice(0, -1)],
    'accents and other scripts': ['Größe des Fensters ändern\nこんにちは世界\nПривет, мир\nمرحبا بالعالم\n', 'Größe des Rahmens ändern\nこんばんは世界\nПривет, Мир!\nمرحبا يا عالم\n'],
    'emoji': ['ok 👍 done 🎉\n👨‍👩‍👧 family\n🇵🇹\n', 'ok 👎 done 🎊\n👨‍👩‍👦 family\n🇪🇸\n'], 'emoji before a change': ['😀😀 let a = 1;\n', '😀😀 let bcd = 1;\n'],
    'emoji: half of a pair changes': ['x😀y\n', 'x😁y\n'], 'combining marks': ['cafe\u0301 au lait\n', 'café au lait\n'],
    'emoji, block near 500 units': ['😀'.repeat(124) + 'ab\n', '😀'.repeat(124) + 'cd\n'], 'emoji, block over 500 units': ['😀'.repeat(125) + 'ab\n', '😀'.repeat(125) + 'cd\n'],
    'line separator': ['a\u2028b\u2029c\n', 'a\u2028B\u2029c\n'], 'NUL and control characters': ['a\0b\x1b[0m\x0bc\x0cd\n', 'a\0B\x1b[1m\x0bc\x0cD\n'],
    'more than 1700 lines': [rows.join('\n') + '\n', moved.join('\n') + '\n'],
    '1699 lines together': [sum(850), sum(849).replace('line 26\n', '')], '1700 lines together': [sum(850), sum(850).replaceAll('line 26\n', 'line 26!\n')],
    'one very long line': [long.join(''), long.map((part, n) => n % 101 === 50 ? part.replace('return', 'return -') : part).join('')],
    'one very long line, first and last changed': ['a' + long.join('').slice(0, 9000) + 'a', 'b' + long.join('').slice(0, 9000) + 'b'],
    'a long word': [word.repeat(20), word.repeat(9) + '-' + word.repeat(11)], 'a word split': ['fooBarBaz(qux)', 'foo_BarBaz(qux, quux)'],
    'word extended': ['import { Baz, Bar } from "foo";\n', 'import { Baz, Bar, Foo } from "foo";\n'], 'inserted before the same': ['import { IBar } from "foo";\n', 'import { IArr, IBar } from "foo";\n'],
    'brackets shared by blocks': ['if (a) {\n  one();\n}\n\nif (b) {\n  two();\n}\n', 'if (a) {\n  one();\n}\n\nif (c) {\n  three();\n}\n\nif (b) {\n  two();\n}\n'],
    'short lines between changes': ['aaaaaa\nbbbbbb\ncccccc\n{\ndddddd\neeeeee\nffffff\n', 'uuuuuu\nvvvvvv\nwwwwww\n{\nxxxxxx\nyyyyyy\nzzzzzz\n'],
    'swapped blocks': [[...code.slice(0, 10), '', ...code.slice(10, 20)].join('\n'), [...code.slice(10, 20), '', ...code.slice(0, 10)].join('\n')],
    'repeated lines': ['x\n'.repeat(30), 'x\n'.repeat(22)], 'repeated lines with one other': ['x\n'.repeat(20) + 'y\n' + 'x\n'.repeat(20), 'x\n'.repeat(35)],
  };
  return Object.entries(cases).map(([name, [old, now]]) => ({ name: `special ${name}`, old, new: now }));
}

/** Small texts over few words and signs: many ways to match, so ties decide. */
function random(count) {
  let state = 20261224;
  const below = limit => { state = (Math.imul(state, 1103515245) + 12345) & 0x7fffffff; return (state >>> 8) % limit; };
  const pick = list => list[below(list.length)];
  const pieces = ['a', 'b', 'foo', 'Bar', 'fooBar', ' ', '  ', '\t', ',', ';', '(', ')', '{', '}', '1', '42', '.', 'é', '😀', '"'];
  const line = () => Array.from({ length: below(9) }, () => pick(pieces)).join('');
  const change = text => { const at = below(text.length + 1); return (text.slice(0, at) + pick(['', pick(pieces), line()]) + text.slice(at + below(4))).replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, ''); };
  return Array.from({ length: count }, (_, n) => {
    const stock = Array.from({ length: 2 + below(6) }, line);
    const old = Array.from({ length: 1 + below(24) }, () => pick(stock));
    const now = old.flatMap(text => { switch (below(8)) { case 0: return []; case 1: return [change(text)]; case 2: return [text, pick(stock)]; case 3: return [' ' + text]; default: return [text]; } });
    return { name: `random ${n}`, old: old.join('\n'), new: now.join('\n') };
  });
}

const own = repository();
const pairs = [
  ...choose(own.filter(pair => lines(pair.old) + lines(pair.new) >= 1700), { count: 2, each: 90_000, total: 120_000 }),
  ...choose(own.filter(pair => lines(pair.old) + lines(pair.new) < 1700), { count: 130, each: 12_000, total: 560_000 }),
  ...choose(crates(), { count: 225, each: 9_000, total: 800_000 }),
  ...special(), ...random(150),
];
for (const pair of pairs) {
  const { old, new: now } = unpack(JSON.parse(JSON.stringify(pack(pair))));
  if (old !== pair.old || now !== pair.new) throw new Error(`${pair.name} does not survive packing`);
}
const text = pairs.map(pair => JSON.stringify(pack(pair)) + '\n').join('');
writeFileSync(join(OUT, 'pairs.jsonl'), text);
writeFileSync(join(OUT, 'LICENSES.txt'), licenses(pairs));
console.log(`${pairs.length} pairs, ${text.length >> 10} KB; ${pairs.filter(pair => pair.name.startsWith('GitGud')).length} from this repository`);
