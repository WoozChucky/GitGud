// Release helper, used by .github/workflows/release.yml:
//   check <tag>            the tag, Cargo.toml and CHANGELOG.md agree
//   notes <tag>            prints that version's section of CHANGELOG.md
//   collect <dir> <repo>   gathers installer, CLI, latest.json and checksums
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const version = /\[workspace\.package\][^[]*?\nversion = "([^"]+)"/.exec(readFileSync('Cargo.toml', 'utf8').replaceAll('\r', ''))[1];

function notes(wanted) {
  const sections = readFileSync('CHANGELOG.md', 'utf8').replaceAll('\r', '').split(/^## /m);
  const section = sections.find(text => text.startsWith(`[${wanted}]`));
  return section?.slice(section.indexOf('\n')).replace(/^\[[^\]]+\]: .*$/gm, '').trim() || null;
}

function fail(message) {
  console.error(message);
  process.exit(1);
}

const [command, ...args] = process.argv.slice(2);
if (command === 'check') {
  if (args[0] !== `v${version}`) fail(`Tag ${args[0]} does not match version ${version} in Cargo.toml`);
  if (!notes(version)) fail(`CHANGELOG.md has no section for ${version}`);
  console.log(`Releasing ${version}`);
} else if (command === 'notes') {
  console.log(notes(args[0].replace(/^v/, '')) ?? fail(`CHANGELOG.md has no section for ${args[0]}`));
} else if (command === 'collect') {
  const [dist, repo] = args;
  const bundle = 'target/release/bundle/nsis';
  const built = `GitGud_${version}_x64-setup.exe`;
  // Without the version, so that .../releases/latest/download/GitGud-Setup.exe
  // always is the newest one.
  const setup = 'GitGud-Setup.exe';
  if (!readdirSync(bundle).includes(`${built}.sig`)) fail(`${bundle} has no signed ${built}`);
  rmSync(dist, { recursive: true, force: true });
  mkdirSync(dist, { recursive: true });
  copyFileSync(join(bundle, built), join(dist, setup));
  // Windows ships bsdtar, which writes zip files.
  const cli = `gud_${version}_x64.zip`;
  execFileSync(process.platform === 'win32' ? join(process.env.SystemRoot, 'System32', 'tar.exe') : 'bsdtar',
    ['-a', '-c', '-f', join(dist, cli), '-C', 'target/release', 'gud.exe', '-C', '../..', 'LICENSE']);
  const platform = {
    signature: readFileSync(join(bundle, `${built}.sig`), 'utf8').trim(),
    url: `https://github.com/${repo}/releases/download/v${version}/${setup}`,
  };
  writeFileSync(join(dist, 'latest.json'), JSON.stringify({
    version, notes: notes(version) ?? '', pub_date: new Date().toISOString(), platforms: { 'windows-x86_64': platform },
  }, null, 2));
  const sums = [setup, cli].map(name => `${createHash('sha256').update(readFileSync(join(dist, name))).digest('hex')}  ${name}\n`);
  writeFileSync(join(dist, 'SHA256SUMS.txt'), sums.join(''));
  console.log(readdirSync(dist).join('\n'));
} else fail('usage: node tools/release.mjs check|notes <tag> | collect <dir> <owner/repo>');
