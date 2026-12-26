import { expect, it, vi } from 'vitest';
import type { ConfirmOptions } from '../shared/shell';
import type { MenuItem } from '../features/overlays/ContextMenu';
import type { FormOptions } from '../features/overlays/FormDialog';
import type { Backend } from './backend';
import { isStaged, isUnstaged, toEntry } from './changes';
import { Commands, type CommandContext, type DragEnd } from './commands';
import { Drafts } from './drafts';
import { translator } from './i18n';
import cases from './menu-cases.json';
import type { Branch, GraphRow, RawEntry, Worktree } from './types';
import { Workspace } from './workspace';

// menus.txt is every menu for the situations in menu-cases.json, with what each
// entry does until git has to answer. Checking out and merging work at once, so
// that what comes after them is there too. operations.txt is what each
// operation is called, what is read again after it, and what it says about
// conflicts.
// crates/gud-ui-core/tests/it builds the same texts for the native interface
// and compares. `npx vitest run menus -u` writes the files.

const PATH = 'C:/src/r';
const { did, never, says } = vi.hoisted(() => {
  const did: string[] = [];
  return { did, never: new Promise<never>(() => {}), says: (what: string, ...texts: Array<string | undefined>) => void did.push([what, ...texts.map(text => JSON.stringify(text ?? ''))].join(' ')) };
});
vi.mock('./clipboard', () => ({ copyText: (text: string) => { says('copy', text); return never; } }));
vi.mock('../features/overlays/overlays', () => ({
  confirmDialog: async ({ title, message, confirmLabel, danger }: ConfirmOptions) => { says(danger ? 'ask in red' : 'ask', title, message, confirmLabel); return true; },
  openForm: ({ title, message, submit }: FormOptions) => {
    says('form', title, message);
    void submit({ name: 'N', url: 'U', dir: 'D', message: '', branch: '', checkout: false });
    return never;
  },
  openExplanation: ({ title, subject }: { title: string; subject?: string }) => { says('panel', title, subject); return { open: true, close: () => {} }; },
  openCreatePull: ({ remote, branch }: { remote: string; branch: string }) => says('pull request', remote, branch),
}));

const named = (args: object) => Object.entries(args).filter(([, value]) => value !== undefined).sort(([a], [b]) => a < b ? -1 : 1).map(([name, value]) => ` ${name}=${JSON.stringify(value)}`).join('');
const WORKED = { code: 0, stdout: '', stderr: '' };
const answers: Record<string, unknown> = { commits_only_on: 2, checkout_branch: null, repo_merge: WORKED };
const invoke = (async (command: string, { path, profile, ...args }: Record<string, unknown> = {}) => {
  expect(profile).toBe(command.startsWith('ai_') ? 'work' : undefined);
  expect(path).toBe(command === 'pick_file' ? undefined : PATH);
  if (command === 'repo_status') return { entries: [] }; // looking changes nothing
  if (command === 'repo_stopped') return null;
  did.push(command + named(args));
  return command in answers ? answers[command] : never;
}) as Backend['invoke'];

type Case = {
  name: string; branch?: string | null; branches?: Partial<Branch>[]; remotes?: Array<{ name: string; url: string }>; remoteBranches?: string[]; worktrees?: Partial<Worktree>[];
  hidden?: string[]; tags?: string[]; stashes?: Array<{ index: string; oid: string; subject: string }>; commits?: Partial<GraphRow>[]; drops?: string[][]; changes?: RawEntry[];
};

function open(given: Case) {
  const workspace = new Workspace({ invoke, listen: () => never }, message => says('say', message));
  workspace.addTab({ path: PATH, alias: null });
  const remoteBranches = given.remoteBranches?.map(name => ({ remote: name.split('/')[0], name: name.split('/').slice(1).join('/'), oid: '', subject: '' })) ?? null;
  workspace.update(PATH, {
    status: given.branch === undefined ? null : { head_oid: null, branch: given.branch, upstream: null, ahead: 0, behind: 0, entries: [] },
    branches: given.branches?.map(branch => ({ upstream: null, ahead: 0, behind: 0, is_current: false, subject: '', ...branch }) as Branch) ?? null,
    remotes: given.remotes ?? null, remoteBranches, worktrees: given.worktrees?.map(worktree => ({ prunable: null, is_main: false, ...worktree }) as Worktree) ?? null, hidden: given.hidden ?? [],
  });
  workspace.setHidden = (_, names, hidden) => { did.push(`hide ${JSON.stringify(names)} ${hidden}`); };
  workspace.open = async path => { says('open', path); return true; };
  workspace.refresh = async () => {
    const target = /^checkout_branch target="(.*)"$/.exec(did.at(-1) ?? '')?.[1];
    if (target) workspace.update(PATH, repo => ({ status: { ...repo.status!, branch: target } }));
  };
  const drafts = new Drafts();
  drafts.change(PATH, { summary: 'M' });
  const context: Partial<CommandContext> = { backend: { invoke, listen: () => never }, workspace, drafts, notify: message => says('say', message), t: () => translator('en'), ui: () => null, profile: () => 'work', ai: () => null, shell: () => ({}) as never };
  return { workspace, commands: new Commands(context as CommandContext) };
}

async function write(workspace: Workspace, items: MenuItem[] | null, indent = ''): Promise<string[]> {
  if (!items) return [indent + '(no menu)'];
  const lines: string[] = items.length ? [] : [indent + '(empty)'];
  for (const [index, item] of items.filter(item => !item.hidden).entries()) {
    if (item.sep && index) lines.push(indent + '---');
    const line = indent + item.label + (item.disabled ? ' (off)' : '') + (item.danger ? ' (red)' : '');
    if (item.children) lines.push(line + ' >', ...await write(workspace, item.children, indent + '    '));
    else if (item.disabled) lines.push(line);
    else {
      const { status } = workspace.repo(PATH)!;
      did.length = 0;
      workspace['operations'] = []; // git never answers here, so the next one would wait for ever
      item.onPick!();
      for (let turn = 0; turn < 50; turn++) await null; // a question is asked at once, its answer takes a few turns
      lines.push(line + ' => ' + did.join('; '));
      workspace.update(PATH, { status });
    }
  }
  return lines;
}

it('are the same in the native interface', async () => {
  const lines: string[] = [];
  for (const given of cases as unknown as Case[]) {
    const { workspace, commands } = open(given);
    const menu = async (name: string, items: MenuItem[] | null) => { lines.push('', '## ' + name, ...await write(workspace, items)); };
    lines.push('', '# ' + given.name);
    const repo = workspace.repo(PATH)!;
    for (const remote of repo.remotes ?? []) await menu('remote ' + remote.name, commands.remoteMenu(PATH, remote));
    for (const branch of repo.branches ?? []) await menu('branch ' + branch.name, commands.branchMenu(PATH, branch));
    for (const branch of repo.remoteBranches ?? []) await menu(`remote branch ${branch.remote}/${branch.name}`, commands.remoteBranchMenu(PATH, branch));
    for (const row of given.commits ?? []) await menu('commit ' + row.oid!.slice(0, 7), commands.commitMenu(PATH, { is_head: false, ...row } as GraphRow));
    for (const name of given.tags ?? []) await menu('tag ' + name, commands.tagMenu(PATH, { name, annotated: false, oid: '', subject: '', date: '' }));
    for (const stash of given.stashes ?? []) await menu('stash ' + stash.index, commands.stashMenu(PATH, stash));
    for (const worktree of repo.worktrees ?? []) await menu('worktree ' + worktree.path, commands.worktreeMenu(PATH, worktree));
    for (const raw of given.changes ?? []) for (const side of ['unstaged', 'staged'] as const) {
      const entry = toEntry(raw)!;
      if (side === 'staged' ? isStaged(entry) : isUnstaged(entry)) await menu(`${side} ${entry.path}`, commands.changeMenu(PATH, entry, side));
    }
    const end = (text: string, digit: string): DragEnd => {
      const [kind, ...name] = text.split(' ');
      return { oid: digit.repeat(40), kind, name: name.join(' ') || null };
    };
    for (const [from, onto] of given.drops ?? []) await menu(`${from} dropped on ${onto}`, commands.dropMenu(PATH, end(from, 'a'), end(onto, 'b')));
  }
  await expect(lines.slice(1).join('\n') + '\n').toMatchFileSnapshot('./menus.txt');
});

it('calls and refreshes operations as the native interface does', async () => {
  const { workspace, commands } = open({ name: 'operations', branch: 'main', branches: [{ name: 'x', oid: '1' }], remotes: [{ name: 'origin', url: 'U' }], remoteBranches: ['origin/x'] });
  Object.assign(answers, { commit_message: 'M', ai_recompose_commit_message: 'M', pick_file: 'F', repo_stopped_loses: { files: [], commits: [], not_kept: [], seen: '' } });
  const [x, stash, file] = [workspace.repo(PATH)!.branches![0], { index: 'stash@{0}', oid: '1', subject: 'S' }, toEntry({ Untracked: { path: 'a' } })!];
  const pick = (items: MenuItem[], label: string) => items.find(item => item.label === label)!;
  const hunk = { header: '', lines: [] } as never;
  // The names are those of `Operation` in crates/gud-ui-core/src/repo.rs.
  const all: Record<string, () => unknown> = {
    Fetch: () => commands.fetch(PATH), Pull: () => commands.pull(PATH), Push: () => commands.push(PATH), PushTags: () => commands.pushTags(PATH),
    AddRemote: () => commands.addRemote(PATH), EditRemote: () => commands['editRemote'](PATH, { name: 'origin', url: 'U' }), RemoveRemote: () => commands['removeRemote'](PATH, 'origin'),
    SetUpstream: () => pick(commands.branchMenu(PATH, x), 'Set upstream').children![0].onPick!(),
    Checkout: () => commands.checkout(PATH, 'x'), CreateBranch: () => commands.createBranch(PATH), RenameBranch: () => commands['renameBranch'](PATH, 'x'),
    DeleteBranch: () => commands.deleteBranch(PATH, 'x'), DeleteRemoteBranch: () => commands['deleteRemoteBranch'](PATH, workspace.repo(PATH)!.remoteBranches![0]),
    DeleteBothBranches: () => commands['deleteRemoteBranch'](PATH, workspace.repo(PATH)!.remoteBranches![0], 'x'),
    Merge: () => commands['merge'](PATH, 'x', 'x'), Rebase: () => commands['rebaseOnto'](PATH, 'x'), InteractiveRebase: () => commands['rebaseInteractive'](PATH, 'x'),
    CherryPick: () => commands.cherryPick(PATH, '1'), Continue: () => commands.continueOperation(PATH, { kind: 'rebase' } as never),
    Skip: () => commands.endOperation(PATH, 'revert', 'skip'), Abort: () => commands.endOperation(PATH, 'rebase', 'abort'),
    Revert: () => commands['revert'](PATH, '1', []), Reset: () => commands['reset'](PATH, '1', 'soft'),
    Stage: () => commands.stage(PATH, [file]), Unstage: () => commands.unstage(PATH, [file]),
    StageHunk: () => commands.applyHunk(PATH, { path: 'a', side: 'unstaged' }, 0, hunk), UnstageHunk: () => commands.applyHunk(PATH, { path: 'a', side: 'staged' }, 0, hunk),
    Discard: () => commands.discard(PATH, [file]), Commit: () => commands.commit(PATH),
    EditMessage: () => commands['editMessage'](PATH, '1'), RecomposeMessage: () => commands['recompose'](PATH, '1'),
    ResolveConflict: () => commands.resolveConflict(PATH, { path: 'a' } as never, 'ours'), ApplyPatch: () => commands.applyPatch(PATH),
    Stash: () => commands.stash(PATH), StashPop: () => commands.applyStash(PATH, stash, true), StashApply: () => commands.applyStash(PATH, stash, false), StashDrop: () => commands['dropStash'](PATH, stash),
    CreateTag: () => commands.createTag(PATH), DeleteTag: () => commands['deleteTag'](PATH, 'v1'),
    AddWorktree: () => commands.addWorktree(PATH), PruneWorktrees: () => commands.pruneWorktrees(PATH), RemoveWorktree: () => commands['removeWorktree'](PATH, { path: 'D' } as Worktree),
    UpdateSubmodules: () => commands.updateSubmodules(PATH, null),
  };
  const lines: string[] = [];
  for (const [name, run] of Object.entries(all)) {
    const operate = vi.spyOn(workspace, 'operate').mockResolvedValue(false);
    void run();
    for (let turn = 0; turn < 50; turn++) await null;
    expect(operate, name).toHaveBeenCalledOnce();
    const [, title, , options] = operate.mock.calls[0];
    lines.push([name, title, options?.changes ?? 'all', ...options?.conflict ? [options.conflict] : []].join(' | '));
    operate.mockRestore();
  }
  await expect(lines.join('\n') + '\n').toMatchFileSnapshot('./operations.txt');
});
