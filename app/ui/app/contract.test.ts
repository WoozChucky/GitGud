// @vitest-environment node
import { parseSync } from 'vite';
import { expect, test } from 'vitest';
import contract from '../../contract.json';
import * as refusals from '../shared/refusals';
import { fakeBackend } from './fake-backend';

// The other half is app/src-tauri/tests/contract.rs, which writes contract.json
// from the Rust sources. Here everything the interface asks for has to be in it.

type Node = { type: string; [key: string]: any };
const commands: Record<string, { args: Record<string, string> }> = contract.commands;
const events: Record<string, unknown> = contract.events;

const files = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });
const nodes: Array<{ file: string; node: Node }> = [];
for (const [file, text] of Object.entries(files)) {
  if (/\.test\.|fake-backend|test-utils/.test(file)) continue;
  const { program, errors } = parseSync(file, text);
  if (errors.length) throw new Error(`${file}: ${errors[0].message}`);
  const walk = (value: unknown): void => {
    if (Array.isArray(value)) value.forEach(walk);
    else if (value && typeof value === 'object') {
      if ('type' in value) nodes.push({ file, node: value as Node });
      Object.values(value).forEach(walk);
    }
  };
  walk(program);
}
const text = (node?: Node): string | null => node?.type === 'Literal' && typeof node.value === 'string' ? node.value : null;
/** What an expression can be: both sides of `a ? b : c`. */
const choices = (node?: Node): Array<Node | undefined> => node?.type === 'ConditionalExpression' ? [...choices(node.consequent), ...choices(node.alternate)] : [node];
const literals = nodes.flatMap(({ file, node }) => text(node) === null ? [] : [{ file, value: text(node)! }]);

/** Functions that are given the name of a command: which argument it is, with
 * the command's arguments after it, and the ones the function adds itself. */
const CALLERS: Record<string, { at: number; adds?: string[] }> = {
  invoke: { at: 0 },
  operate: { at: 2, adds: ['path'] }, // commands.ts
  optional: { at: 1, adds: ['path'] }, // workspace.ts
  mutateProfiles: { at: 0 }, changeSaved: { at: 0 }, // app.ts
  settle: { at: 0, adds: ['sessionId'] }, useSessionQueue: { at: 2 }, // git-prompts
  run: { at: 0, adds: ['profile'] }, // AiSettings.tsx
};
const calls = nodes.flatMap(({ file, node }) => {
  if (node.type !== 'CallExpression') return [];
  const called = node.callee.type === 'MemberExpression' ? node.callee.property.name : node.callee.name;
  return [{ file, called: called as string, args: node.arguments as Node[] }];
});
const asked = calls.flatMap(({ file, called, args }) => {
  const caller = Object.hasOwn(CALLERS, called) ? CALLERS[called] : null;
  if (!caller) return [];
  const names = choices(args[caller.at]), sent = choices(args[caller.at + 1]);
  // `invoke(a ? 'x' : 'y', a ? { … } : { … })`: each command with its own arguments.
  return names.flatMap((node, at) => text(node) === null ? [] : [{ file, command: text(node)!, adds: caller.adds ?? [], sent: names.length === sent.length ? [sent[at]] : sent }]);
});

/** Names put together while running, with what stands for each `*`. */
const HOSTS = ['github', 'gitlab', 'bitbucket', 'azure', 'codeberg'];
const TRACKERS = ['jira', 'trello'];
const COMPOSED: Record<string, string[]> = {
  '*_connect': [...HOSTS, ...TRACKERS], '*_disconnect': [...HOSTS, ...TRACKERS], '*_token_status': [...HOSTS, ...TRACKERS],
  '*_status': TRACKERS, '*_issue': TRACKERS, '*_list_comments': TRACKERS, '*_add_comment': TRACKERS,
  'repo_*_continue': ['rebase', 'cherry_pick'], 'repo_*_abort': ['rebase', 'cherry_pick'],
};

/** Words that look like the name of a command and are none. */
const OTHER_WORDS = [
  'cherry_pick', 'default_branch_commit', 'delete_remote_force', 'detached_head_commit', 'diff_tool', 'git_email', 'git_name', 'merge_tool', 'request_changes',
];

test('every command the interface asks for exists', () => {
  expect(asked.length).toBeGreaterThan(150);
  expect(asked.filter(({ command }) => !Object.hasOwn(commands, command)).map(({ file, command }) => `${file}: ${command}`)).toEqual([]);
});

test('every argument the interface sends is one the command takes, and none it needs is missing', () => {
  const wrong = asked.flatMap(({ file, command, adds, sent: all }) => all.flatMap(sent => {
    const known = commands[command]?.args;
    if (!known || (sent && sent.type !== 'ObjectExpression')) return []; // put together elsewhere
    const properties: Node[] = sent?.properties ?? [];
    const names = [...adds, ...properties.flatMap(({ type, computed, key }) => type === 'Property' && !computed ? [key.name ?? key.value] : [])];
    const complete = properties.length + adds.length === names.length;
    return [
      ...names.filter(name => !Object.hasOwn(known, name)).map(name => `${file}: ${command} does not take ${name}`),
      ...Object.keys(known).filter(name => complete && !known[name].startsWith('Option<') && !names.includes(name)).map(name => `${file}: ${command} needs ${name}`),
    ];
  }));
  expect(wrong).toEqual([]);
});

test('names of commands in variables and lists exist too', () => {
  const unknown = literals.filter(({ value }) => /^[a-z]+(_[a-z]+)+$/.test(value) && !Object.hasOwn(commands, value) && !OTHER_WORDS.includes(value));
  expect(unknown.map(({ file, value }) => `${file}: ${value}`)).toEqual([]);
});

test('names of commands put together while running exist', () => {
  const found = nodes.flatMap(({ node }) => {
    if (node.type === 'BinaryExpression' && node.operator === '+') {
      return [node.left, node.right].some(side => /^_[a-z_]+$|^[a-z_]+_$/.test(text(side) ?? '')) ? [`${text(node.left) ?? '*'}${text(node.right) ?? '*'}`] : [];
    }
    const pattern = node.type === 'TemplateLiteral' && node.expressions.length ? node.quasis.map((part: Node) => part.value.cooked).join('*') : '';
    return /^[a-z_*]*(\*_|_\*)[a-z_*]*$/.test(pattern) ? [pattern] : [];
  });
  expect([...new Set(found)].sort()).toEqual(Object.keys(COMPOSED).sort());
  const names = Object.entries(COMPOSED).flatMap(([pattern, parts]) => parts.map(part => pattern.replace('*', part)));
  expect(names.filter(name => !Object.hasOwn(commands, name))).toEqual([]);
});

test('every command of the pretended backend exists', () => {
  expect(Object.keys(fakeBackend().handlers).filter(name => !Object.hasOwn(commands, name))).toEqual([]);
});

test('the interface knows what the backend says when it refuses', () => {
  const files = import.meta.glob<string>(['../../../crates/gud-app/src/account.rs', '../../../crates/gud-http/src/address.rs'], { query: '?raw', import: 'default', eager: true });
  const said = Object.values(files).join('\n').replaceAll(/=\s+"/g, '= "');
  for (const [name, text] of Object.entries(refusals)) if (typeof text === 'string') expect(said).toContain(`pub const ${name}: &str = "${text}";`);
  expect([...said.matchAll(/^pub const \w+: &str/gm)]).toHaveLength(Object.values(refusals).filter(value => typeof value === 'string').length);
});

test('the interface tells every command that asks for it which profile shows', () => {
  const asking = Object.keys(commands).filter(name => commands[name].args.profile === 'Option<ProfileId>');
  expect([...refusals.OF_THE_ACTIVE_PROFILE].sort()).toEqual(asking.sort());
});

/** They work on a repository, but not with the name, the logins or the lists of a
 * profile. Commands that write files out are not among them: a filter such as
 * that of Git LFS may have to download them. */
const FOR_ANY_PROFILE = [
  // Only read.
  'commit_details', 'commit_file_sides', 'commit_message', 'commits_only_on',
  'pull_commits', 'repo_blame', 'repo_conflicts', 'repo_diff', 'repo_diff_hunks', 'repo_files', 'repo_graph', 'repo_lists', 'repo_overview', 'repo_reflog',
  'repo_stash_list', 'repo_status', 'repo_submodules', 'working_file_sides',
  'repo_to_merge', 'repo_stopped', 'repo_stopped_loses', 'repo_kept',
  // Change what Git knows, and no files.
  'add_remote', 'create_branch', 'delete_branch', 'remove_remote', 'rename_branch', 'repo_stash_drop', 'repo_tag_delete', 'repo_worktree_prune', 'repo_worktree_remove',
  'repo_kept_delete',
  'set_remote_url', 'set_upstream', 'stage_files', 'stage_hunk', 'unstage_files', 'unstage_hunk',
  // Start another program, or end what was open.
  'close_repo', 'open_externally', 'open_file_in_editor', 'open_in_diff_tool', 'open_in_merge_tool', 'terminal_open',
];

test('every other command for a repository is told whom it is for', () => {
  const silent = Object.keys(commands).filter(name => {
    const { args } = commands[name];
    return 'path' in args && !['profile', 'account', 'host'].some(whom => whom in args);
  });
  expect(silent.sort()).toEqual([...FOR_ANY_PROFILE].sort());
});

test('every event the interface listens to is sent', () => {
  const heard = [
    ...calls.flatMap(({ called, args }) => called === 'listen' ? [text(args[0])] : called === 'useSessionQueue' ? [text(args[1])] : []),
    ...literals.map(({ value }) => value).filter(value => /^(gud|cli):\/\//.test(value)),
  ].filter(name => name !== null);
  expect(new Set(heard).size).toBe(12);
  expect(heard.filter(name => !Object.hasOwn(events, name))).toEqual([]);
});
