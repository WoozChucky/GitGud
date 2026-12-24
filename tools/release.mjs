// Release helper, used by .github/workflows/release.yml:
//   check <tag>            the tag and Cargo.toml agree
//   notes [tag]            prints what changed since the release before it
//   collect <dir> <repo>   gathers installer, CLI, latest.json and checksums
import { createHash, createPublicKey, verify } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const version = /\[workspace\.package\][^[]*?\nversion = "([^"]+)"/.exec(readFileSync('Cargo.toml', 'utf8').replaceAll('\r', ''))[1];

const git = (...args) => execFileSync('git', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();

/** What changed since the release before `ref`: the subjects of the commits
 * that touch the app. The website, the documentation and CI are left out. */
function notes(ref) {
  let before = null;
  try { before = git('describe', '--tags', '--abbrev=0', '--match', 'v*', `${ref}^`); } catch { /* the first release */ }
  const commits = git('log', '--no-merges', '--format=%h%x09%an%x09%s', before ? `${before}..${ref}` : ref, '--', 'app', 'crates', 'Cargo.toml', 'Cargo.lock')
    .split('\n').filter(Boolean).map(line => line.split('\t')).filter(([, , subject]) => !/^Release \d/.test(subject));
  const list = wanted => commits.filter(([, author]) => author.includes('[bot]') === wanted).map(([hash, , subject]) => `- ${subject} (${hash})`).join('\n');
  const updates = list(true);
  return [
    list(false), updates && `### Dependencies\n\n${updates}`,
    before && `[All changes](https://github.com/${process.env.GITHUB_REPOSITORY ?? 'WoozChucky/GitGud'}/compare/${before}...${ref})`,
  ].filter(Boolean).join('\n\n');
}

/** Throws unless `signature`, the text of the .sig file `tauri build` writes, was
 * made for `file` with the key that belongs to `publicKey`, as in
 * tauri.conf.json. `tauri build` itself only warns when they do not match, and
 * installed copies would refuse the update. */
export function verifySignature(file, signature, publicKey) {
  const lines = text => Buffer.from(text, 'base64').toString().split(/\r?\n/);
  const key = Buffer.from(lines(publicKey)[1] ?? '', 'base64'); // 'Ed', 8 bytes of id, 32 of key
  if (key.length !== 42) throw new Error('not a minisign public key');
  const [, first = '', comment = '', second = ''] = lines(signature);
  const signed = Buffer.from(first, 'base64'); // 'ED', 8 bytes of id, 64 of signature
  const prefix = 'trusted comment: ';
  if (signed.length !== 74 || signed.toString('latin1', 0, 2) !== 'ED' || !comment.startsWith(prefix)) throw new Error('not a minisign signature');
  if (!signed.subarray(2, 10).equals(key.subarray(2, 10))) throw new Error('signed with another key');
  const ed25519 = Buffer.from('302a300506032b6570032100', 'hex'); // the DER header of such a key
  const publicObject = createPublicKey({ key: Buffer.concat([ed25519, key.subarray(10)]), format: 'der', type: 'spki' });
  const own = signed.subarray(10);
  if (!verify(null, createHash('blake2b512').update(file).digest(), publicObject, own)) throw new Error('the signature does not belong to the file');
  if (!verify(null, Buffer.concat([own, Buffer.from(comment.slice(prefix.length))]), publicObject, Buffer.from(second, 'base64'))) throw new Error('the trusted comment was altered');
}

function fail(message) {
  console.error(message);
  process.exit(1);
}

function run(command, args) {
  if (command === 'check') {
    if (args[0] !== `v${version}`) fail(`Tag ${args[0]} does not match version ${version} in Cargo.toml`);
    console.log(`Releasing ${version}`);
  } else if (command === 'notes') {
    console.log(notes(args[0] ?? 'HEAD'));
  } else if (command === 'collect') {
    const [dist, repo] = args;
    const bundle = 'target/release/bundle/nsis';
    const built = `GitGud_${version}_x64-setup.exe`;
    // Without the version, so that .../releases/latest/download/GitGud-Setup.exe
    // always is the newest one.
    const setup = 'GitGud-Setup.exe';
    if (!readdirSync(bundle).includes(`${built}.sig`)) fail(`${bundle} has no signed ${built}`);
    const signature = readFileSync(join(bundle, `${built}.sig`), 'utf8').trim();
    try {
      verifySignature(readFileSync(join(bundle, built)), signature, JSON.parse(readFileSync('app/src-tauri/tauri.conf.json', 'utf8')).plugins.updater.pubkey);
    } catch (error) { fail(`Installed copies would refuse ${built}: ${error.message}`); }
    rmSync(dist, { recursive: true, force: true });
    mkdirSync(dist, { recursive: true });
    copyFileSync(join(bundle, built), join(dist, setup));
    // Windows ships bsdtar, which writes zip files.
    const cli = `gud_${version}_x64.zip`;
    execFileSync(process.platform === 'win32' ? join(process.env.SystemRoot, 'System32', 'tar.exe') : 'bsdtar',
      ['-a', '-c', '-f', join(dist, cli), '-C', 'target/release', 'gud.exe', '-C', '../..', 'LICENSE']);
    const platform = {
      signature,
      url: `https://github.com/${repo}/releases/download/v${version}/${setup}`,
    };
    writeFileSync(join(dist, 'latest.json'), JSON.stringify({
      version, pub_date: new Date().toISOString(), platforms: { 'windows-x86_64': platform },
    }, null, 2));
    const sums = [setup, cli].map(name => `${createHash('sha256').update(readFileSync(join(dist, name))).digest('hex')}  ${name}\n`);
    writeFileSync(join(dist, 'SHA256SUMS.txt'), sums.join(''));
    console.log(readdirSync(dist).join('\n'));
  } else fail('usage: node tools/release.mjs check <tag> | notes [tag] | collect <dir> <owner/repo>');
}

// Only when started as a program: the tests import this file.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [command, ...args] = process.argv.slice(2);
  run(command, args);
}
