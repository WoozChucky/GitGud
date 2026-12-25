// Checks that every dependency shipped with GitGud has a license that allows
// it. With a file name, also writes all license texts there for the installer.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const ALLOWED = new Set(['MIT', 'MIT-0', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'BSD-1-Clause', 'BSD-2-Clause', 'BSD-3-Clause',
  'ISC', 'Zlib', '0BSD', 'BSL-1.0', 'CC0-1.0', 'Unlicense', 'Unicode-3.0', 'Unicode-DFS-2016', 'MPL-2.0', 'CDLA-Permissive-2.0', 'bzip2-1.0.6', 'SunPro']);

/** SPDX expressions, as far as crates use them: AND binds tighter than OR. */
function allowed(expression) {
  const tokens = expression.replaceAll('/', ' OR ').match(/\(|\)|[^\s()]+/g) ?? [];
  let at = 0;
  const any = () => { let ok = all(); while (tokens[at] === 'OR') { at++; const next = all(); ok ||= next; } return ok; };
  const all = () => { let ok = one(); while (tokens[at] === 'AND') { at++; const next = one(); ok &&= next; } return ok; };
  const one = () => {
    if (tokens[at] === '(') { at++; const ok = any(); at++; return ok; }
    let name = tokens[at++];
    if (tokens[at] === 'WITH') { name += ` WITH ${tokens[at + 1]}`; at += 2; }
    return ALLOWED.has(name);
  };
  return any();
}

const texts = folder => existsSync(folder) ? readdirSync(folder).filter(name => /^(licen[cs]e|copying|notice|unlicense)/i.test(name) && !/\.(rs|js|html)$/i.test(name))
  .flatMap(name => { try { return [readFileSync(join(folder, name), 'utf8').replaceAll('\r', '').trim()]; } catch { return []; } }) : [];

const cargo = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked', '--filter-platform', 'x86_64-pc-windows-msvc'], { encoding: 'utf8', maxBuffer: 1 << 28 }));
const own = new Set(cargo.workspace_members);
// Tests and build scripts are not shipped.
const nodes = new Map(cargo.resolve.nodes.map(node => [node.id, node]));
const shipped = new Set();
const visit = id => {
  if (shipped.has(id)) return;
  shipped.add(id);
  for (const dep of nodes.get(id).deps) if (dep.dep_kinds.some(({ kind }) => kind === null)) visit(dep.pkg);
};
own.forEach(visit);
const packages = cargo.packages.filter(({ id }) => shipped.has(id) && !own.has(id))
  .map(({ name, version, license, manifest_path }) => ({ name, version, license, texts: texts(dirname(manifest_path)) }));

for (const name of ['react', 'react-dom', 'scheduler', 'marked']) {
  const { version, license } = JSON.parse(readFileSync(`node_modules/${name}/package.json`, 'utf8'));
  packages.push({ name, version, license, texts: texts(`node_modules/${name}`) });
}
const vendor = 'app/frontend/vendor';
const read = (...files) => files.map(file => readFileSync(join(vendor, file), 'utf8').replaceAll('\r', '').trim());
packages.push({ name: 'monaco-editor', version: '0.58.0', license: 'MIT', texts: read('monaco/LICENSE', 'monaco/ThirdPartyNotices.txt') },
  { name: '@xterm/xterm', version: '6.0.0', license: 'MIT', texts: read('LICENSE-xterm.txt') },
  { name: '@xterm/addon-fit', version: '0.11.0', license: 'MIT', texts: read('LICENSE-addon-fit.txt') },
  // Parts of these are translated to Rust.
  { name: 'monaco-editor in gud-diff, gud-highlight, gud-ui-core and gitgud-native', version: '0.58.0', license: 'MIT', texts: read('../../../crates/gud-diff/LICENSE-monaco.txt') },
  { name: 'jsonc-parser in gud-highlight', version: 'as in monaco-editor 0.58.0', license: 'MIT', texts: read('../../../crates/gud-highlight/LICENSE-monaco.txt') },
  { name: 'fdlibm in gud-diff', version: '5.3', license: 'SunPro', texts: read('../../../crates/gud-diff/LICENSE-fdlibm.txt') });

const refused = packages.filter(({ license }) => !license || !allowed(license));
if (refused.length) {
  console.error('Licenses that need a decision:\n' + refused.map(({ name, version, license }) => `  ${name} ${version}: ${license}`).join('\n'));
  process.exit(1);
}
console.log(`${packages.length} dependencies, all with an accepted license`);

if (process.argv[2]) {
  const byText = new Map();
  for (const { name, version, license, texts } of packages) {
    for (const text of texts.length ? texts : [`Licensed under ${license}; the package comes without a copy of the text.`]) {
      byText.set(text, [...byText.get(text) ?? [], `${name} ${version} (${license})`]);
    }
  }
  const rule = '='.repeat(78);
  const git = 'Git for Windows, offered by the installer, is a separate program under the\nGNU General Public License, version 2. Its source code is at\nhttps://github.com/git-for-windows/git';
  writeFileSync(process.argv[2], `GitGud contains the software below.\n\n${git}\n\n` + [...byText].map(([text, names]) => `${rule}\n${names.join('\n')}\n${rule}\n\n${text}\n`).join('\n'));
}
