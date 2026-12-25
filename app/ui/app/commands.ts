import type { CommitScope } from '../features/changes/CommitComposer';
import type { ChangeEntry, ChangeSide } from '../features/changes/ChangesList';
import type { DiffHunk } from '../features/changes/ChangesDiff';
import type { MenuItem } from '../features/overlays/ContextMenu';
import { confirmDialog, openCreatePull, openExplanation, openForm, promptDialog } from '../features/overlays/overlays';
import type { PullJump, PullRequest } from '../shared/hosting';
import type { ConfirmOptions, Shell, Translate } from '../shared/shell';
import type { Backend } from './backend';
import { isStaged, isUnstaged, namesOn, splitChanges } from './changes';
import { copyText } from './clipboard';
import { joinMessage, type Drafts } from './drafts';
import { branchUrl, commitUrl, pullRequestUrl, splitRemoteRef } from './links';
import type { Branch, ConflictFile, EndedOutput, GraphRow, Losses, OpOutput, Remote, RemoteBranch, StashEntry, Status, Stopped, Submodule, Tag, UiSettings, Worktree } from './types';
import { askBeforeContinue, askBeforeEnd, losesNothing, type How } from './stopped';
import { failureReason, type Notify, type OperationOptions, type Workspace } from './workspace';

/** A branch name as it is typed: git allows no spaces. */
const branchName = (value: string) => value.replace(/\s+/g, '-');
const DIVERGED = /not possible to fast-forward|diverg/i;
const short = (oid: string) => oid.slice(0, 7);
type ResetMode = 'soft' | 'mixed' | 'hard';
/** One end of a branch drag: `name` is null for a commit without branches. */
export type DragEnd = { oid: string; name: string | null; kind: string };

export type CommandContext = {
  backend: Backend;
  workspace: Workspace;
  drafts: Drafts;
  notify: Notify;
  t: () => Translate;
  ui: () => UiSettings | null;
  profile: () => string;
  /** Name of the AI provider in use. */
  ai: () => string | null;
  shell: () => Shell;
  /** Shows a new pull request among those of the repository. */
  showPull: (jump: PullJump) => void;
  /** The remotes have just been asked for news. */
  fetched: (path: string) => void;
  /** Something was ended, and what was in no commit is in this copy. */
  kept: (path: string, copy: string, hasPlace: boolean) => void;
};

/** Everything the user can do to a repository. Each command captures its path
 * up front, so switching tabs mid-way never redirects it. */
export class Commands {
  constructor(private context: CommandContext) {}

  private t: Translate = (key, vars) => this.context.t()(key, vars);
  private get invoke() { return this.context.backend.invoke; }
  private get profile() { return this.context.profile(); }
  private get workspace() { return this.context.workspace; }
  private get notify() { return this.context.notify; }
  confirm = (options: ConfirmOptions) => confirmDialog(options, this.context.t());

  /** The file in conflict whose text is being typed, and in no file yet. */
  private unsaved: string | null = null;
  setUnsaved = (file: string | null): void => { this.unsaved = file; };
  hasUnsaved = (): boolean => this.unsaved !== null;
  /** Before GitGud ends: whether that text may be lost. */
  mayLose = async (): Promise<boolean> => this.unsaved === null || this.confirm({
    title: this.t('merge.endTitle'), message: this.t('merge.endHint', { files: this.unsaved }), confirmLabel: this.t('merge.endAll'), danger: true,
  });
  private repo = (path: string) => this.workspace.repo(path);
  private fail = (error: unknown) => this.notify(String(error), true);

  private operate(path: string, title: string, command: string, args: Record<string, unknown> = {}, options: OperationOptions = {}) {
    return this.workspace.operate(path, title, () => this.invoke(command, { path, ...args }), options);
  }

  /** Runs an operation from a form: its error belongs in the form. */
  private async inForm(run: (options: OperationOptions) => Promise<boolean>): Promise<string | null> {
    let failure: string | null = null;
    const done = await run({ onError: text => { failure = text; } });
    return done ? null : failure ?? '';
  }

  copy = (text: string): void => {
    void copyText(text).then(copied => copied && this.notify(this.t('toasts.copied')));
  };
  openWeb = (url: string | null): void => {
    if (url === null) this.notify(this.t('toasts.noWebPage'), true);
    else this.invoke('open_in_browser', { url }).catch(this.fail);
  };

  // ---- remotes ----

  fetch = async (path: string, remote: string | null = null): Promise<boolean> => {
    const fetched = await this.operate(path, this.t('repoHeader.fetch'), 'fetch_remote', { remote }, { done: this.t('toasts.fetched') });
    if (fetched && remote === null) this.context.fetched(path);
    return fetched;
  };

  /** Fast-forwards; when both sides moved, asks how to combine them. */
  pull = async (path: string): Promise<void> => {
    let diverged = false;
    const stays = this.workspace.sameProfile();
    await this.operate(path, this.t('repoHeader.pull'), 'pull_repo', {}, {
      done: this.t('toasts.pulled'),
      onError: text => {
        diverged = DIVERGED.test(text);
        if (!diverged) this.notify(failureReason(text), true);
      },
    });
    const upstream = this.repo(path)?.status?.upstream;
    if (diverged && upstream && await stays()) await this.combine(path, upstream);
  };

  /** Both the current branch and `upstream` have commits of their own. */
  private combine = (path: string, upstream: string) =>
    openForm({
      title: this.t('modal.diverged'),
      message: this.t('modal.divergedHint', { upstream }),
      fields: [{
        name: 'how', label: this.t('modal.divergedHow'), type: 'select', value: 'merge',
        options: [{ value: 'merge', label: this.t('modal.divergedMerge', { upstream }) }, { value: 'rebase', label: this.t('modal.divergedRebase', { upstream }) }],
      }],
      confirmLabel: this.t('modal.combine'),
      submit: async ({ how }) => {
        if (how === 'rebase') await this.rebaseOnto(path, upstream);
        else await this.merge(path, upstream, upstream);
        return null;
      },
    }, this.context.t());

  push = (path: string): Promise<boolean> => {
    const current = this.repo(path)?.branches?.find(branch => branch.is_current);
    if (current && !current.upstream) return this.publish(path, current.name);
    return this.runPush(path, { remote: null, branch: null, setUpstream: false });
  };

  private runPush(path: string, args: { remote: string | null; branch: string | null; setUpstream: boolean }) {
    return this.operate(path, this.t('repoHeader.push'), 'push_repo', args, {
      done: this.t('toasts.pushed'),
      onError: text => this.notify(/fetch first|non-fast-forward/i.test(text) ? this.t('toasts.pushRejected') : failureReason(text), true),
    });
  }

  /** First push of a branch: creates it on the remote and tracks it. */
  private async publish(path: string, name: string): Promise<boolean> {
    const remotes = this.repo(path)?.remotes ?? [];
    if (!remotes.length) {
      this.notify(this.t('toasts.noRemote'), true);
      return false;
    }
    const remote = (remotes.find(other => other.name === 'origin') ?? remotes[0]).name;
    return this.runPush(path, { remote, branch: name, setUpstream: true });
  }

  private pushBranch(path: string, branch: Branch): Promise<boolean> {
    if (!branch.upstream) return this.publish(path, branch.name);
    const target = splitRemoteRef(branch.upstream);
    return this.runPush(path, { remote: target.remote, branch: `${branch.name}:refs/heads/${target.branch}`, setUpstream: false });
  }

  private remoteFor(path: string, name: string | null) {
    const remotes = this.repo(path)?.remotes ?? [];
    return remotes.find(remote => remote.name === name) ?? remotes.find(remote => remote.name === 'origin') ?? remotes[0] ?? null;
  }

  addRemote = (path: string) => openForm({
    title: this.t('modal.addRemote'),
    message: this.t('modal.addRemoteHint'),
    fields: [
      { name: 'name', label: this.t('modal.name'), value: this.repo(path)?.remotes?.length ? '' : 'origin', required: true, transform: branchName },
      { name: 'url', label: this.t('repoDialog.url'), placeholder: 'https://github.com/owner/repo.git', required: true },
    ],
    confirmLabel: this.t('common.add'),
    submit: async ({ name, url }) => {
      const stays = this.workspace.sameProfile();
      const error = await this.inForm(options => this.operate(path, this.t('modal.addRemote'), 'add_remote', { name, url: String(url).trim() }, options));
      // With the logins it was added for, but the form does not wait for it.
      if (error === null) void stays().then(same => { if (same) void this.fetch(path, String(name)); });
      return error;
    },
  }, this.context.t());

  private editRemote = (path: string, remote: Remote) => openForm({
    title: this.t('modal.editRemote', { name: remote.name }),
    fields: [{ name: 'url', label: this.t('repoDialog.url'), value: remote.url, required: true }],
    confirmLabel: this.t('common.save'),
    submit: ({ url }) => this.inForm(options => this.operate(path, this.t('modal.editRemote', { name: remote.name }), 'set_remote_url', { name: remote.name, url: String(url).trim() }, options)),
  }, this.context.t());

  private removeRemote = async (path: string, name: string): Promise<void> => {
    if (!await this.confirm({ title: this.t('modal.removeRemote'), message: this.t('modal.removeRemoteHint', { name }), confirmLabel: this.t('modal.remove'), danger: true })) return;
    await this.operate(path, this.t('modal.removeRemote'), 'remove_remote', { name });
  };

  remoteMenu = (path: string, remote: Remote): MenuItem[] => [
    { label: this.t('sidebar.fetchRemote', { name: remote.name }), onPick: () => void this.fetch(path, remote.name) },
    { label: this.t('menu.editRemote'), sep: true, onPick: () => void this.editRemote(path, remote) },
    { label: this.t('menu.copyUrl'), onPick: () => this.copy(remote.url) },
    { label: this.t('menu.removeRemote'), sep: true, danger: true, onPick: () => void this.removeRemote(path, remote.name) },
  ];

  // ---- checkout, merge, rebase ----

  /** Offers to stash when local changes are in the way. */
  checkout = async (path: string, target: string): Promise<boolean> => {
    let blocked = false;
    const title = this.t('menu.checkout');
    const switched = await this.operate(path, title, 'checkout_branch', { target }, {
      done: this.t('toasts.checkedOut', { target }),
      onError: text => {
        blocked = /would be overwritten/i.test(text);
        if (!blocked) this.notify(failureReason(text), true);
      },
    });
    if (switched) return true;
    if (!blocked || !await this.confirm({
      title: this.t('modal.checkoutBlocked'), message: this.t('modal.checkoutBlockedHint', { target }), confirmLabel: this.t('modal.stashAndCheckout'),
    })) return false;
    if (!await this.operate(path, this.t('tabs.changes.stash'), 'repo_stash_push', { message: this.t('modal.autoStash', { target }), untracked: true })) return false;
    return this.operate(path, title, 'checkout_branch', { target }, { done: this.t('toasts.checkedOutStashed', { target }) });
  };

  /** Switches to the local branch for a remote one and moves it there, creating
   * it when missing: checking out the remote ref itself would detach HEAD. */
  checkoutRemote = async (path: string, fullName: string): Promise<void> => {
    const { branch } = splitRemoteRef(fullName);
    if (!this.repo(path)?.branches?.some(other => other.name === branch)
      && !await this.operate(path, this.t('modal.createBranch'), 'create_branch', { name: branch, startPoint: fullName })) return;
    if (this.repo(path)?.status?.branch !== branch && !await this.checkout(path, branch)) return;
    const place = this.repo(path)?.remoteBranches?.find(other => `${other.remote}/${other.name}` === fullName)?.oid;
    const isThere = () => this.repo(path)?.status?.head_oid === place;
    if (!place || isThere()) return;
    let diverged = false;
    const moved = await this.operate(path, this.t('menu.merge'), 'repo_merge', { oid: fullName, ffOnly: true }, {
      onError: text => {
        diverged = DIVERGED.test(text);
        if (!diverged) this.notify(failureReason(text), true);
      },
    });
    // Without moving, the local branch already has everything and more.
    if (moved) this.notify(this.t(isThere() ? 'toasts.movedTo' : 'toasts.aheadOf', { branch, target: fullName }));
    if (diverged) await this.combine(path, fullName);
  };

  checkoutRef = (path: string, ref: { name: string; kind: string }): Promise<unknown> =>
    ref.kind === 'remote' ? this.checkoutRemote(path, ref.name) : this.checkout(path, ref.name);

  private merge = (path: string, revision: string, name: string, ffOnly = false) =>
    this.operate(path, this.t('menu.merge'), 'repo_merge', { oid: revision, ffOnly }, {
      done: this.t('toasts.merged', { name }), conflict: this.t('toasts.stoppedOnConflicts'),
    });
  private rebaseOnto = (path: string, base: string) =>
    this.operate(path, this.t('menu.rebase'), 'repo_rebase_onto', { base }, {
      done: this.t('toasts.rebased', { base }), conflict: this.t('toasts.stoppedOnConflicts'),
    });
  private rebaseInteractive = (path: string, base: string) =>
    this.operate(path, this.t('tabs.branches.rebase'), 'repo_rebase_start', { base }, { conflict: this.t('toasts.stoppedOnConflicts') });
  cherryPick = (path: string, oid: string) =>
    this.operate(path, this.t('tabs.commits.cherryPick'), 'repo_cherry_pick', { oids: [oid] }, {
      done: this.t('toasts.cherryPicked', { oid: short(oid) }), conflict: this.t('toasts.stoppedOnConflicts'),
    });

  continueOperation = async (path: string, stopped: Stopped): Promise<boolean> => {
    const question = askBeforeContinue(stopped, this.context.drafts.get(path).draft, this.context.t());
    if (question && !await this.confirm(question)) return false;
    return this.operate(path, this.t('common.continue'), 'repo_stopped_continue', { kind: stopped.kind }, { conflict: this.t('toasts.stoppedOnConflicts') });
  };
  /** Goes back to where it began, or leaves the commit out that it waits with.
   * Asks before, and names the work that is in no commit. */
  endOperation = async (path: string, kind: Stopped['kind'], how: How): Promise<boolean> => {
    const stays = this.workspace.sameProfile();
    let losses: Losses;
    try { losses = await this.invoke<Losses>('repo_stopped_loses', { path, kind, how }); }
    catch (error) { this.fail(error); return false; }
    // To leave out a commit of which nothing is left takes nothing away.
    if ((how === 'abort' || !losesNothing(losses)) && !await this.confirm(askBeforeEnd(kind, how, losses, this.context.t()))) return false;
    if (!await stays()) {
      this.notify(this.t('toasts.otherProfile'), true);
      return false;
    }
    const args = { path, kind, agreed: losses.seen }, copies: string[] = [];
    const end = async () => {
      const ended = await (how === 'abort' ? this.invoke<EndedOutput>('repo_stopped_abort', args) : this.invoke<EndedOutput>('repo_stopped_skip', args));
      if (ended.kept) copies.push(ended.kept);
      return ended;
    };
    const title = this.t(how === 'abort' ? 'common.abort' : 'merge.stopped.skip');
    const isOver = await this.workspace.operate(path, title, end, how === 'abort' ? {} : { conflict: this.t('toasts.stoppedOnConflicts') });
    // What went wrong is told first, and the copy only behind the bell.
    if (copies.length && await stays()) copies.forEach(copy => this.context.kept(path, copy, isOver));
    return isOver;
  };

  private revert = async (path: string, oid: string, parents: string[]): Promise<void> => {
    const isMerge = parents.length > 1;
    if (isMerge && !await this.confirm({ title: this.t('menu.revertCommit'), message: this.t('modal.revertMerge') })) return;
    await this.operate(path, this.t('menu.revertCommit'), 'repo_revert', { oid, mainline: isMerge ? 1 : null }, {
      done: this.t('toasts.reverted', { oid: short(oid) }), conflict: this.t('toasts.stoppedOnConflicts'),
    });
  };

  private reset = async (path: string, oid: string, mode: ResetMode): Promise<void> => {
    if (mode === 'hard' && !await this.confirm({ title: this.t('menu.resetHard'), message: this.t('modal.resetHard'), confirmLabel: this.t('menu.reset'), danger: true })) return;
    await this.operate(path, this.t('menu.reset'), 'repo_reset', { oid, mode }, { done: this.t('toasts.resetTo', { oid: short(oid) }) });
  };

  private resetItems = (path: string, oid: string): MenuItem[] => (['soft', 'mixed', 'hard'] as const).map(mode => ({
    label: this.t({ soft: 'menu.resetSoft', mixed: 'menu.resetMixed', hard: 'menu.resetHard' }[mode]),
    danger: mode === 'hard',
    onPick: () => void this.reset(path, oid, mode),
  }));

  // ---- branches ----

  createBranch = (path: string, start?: { oid: string; label: string }, name = '') => openForm({
    title: this.t('modal.createBranch'),
    message: this.t('modal.startingAt', { start: start?.label ?? this.repo(path)?.status?.branch ?? 'HEAD' }),
    fields: [
      { name: 'name', label: this.t('modal.name'), value: name, placeholder: this.t('modal.branchNamePlaceholder'), required: true, transform: branchName },
      { name: 'checkout', label: this.t('modal.checkoutAfter'), type: 'checkbox', value: true },
    ],
    confirmLabel: this.t('common.create'),
    submit: async ({ name, checkout }) => {
      const failure = await this.inForm(options => this.operate(path, this.t('modal.createBranch'), 'create_branch', { name, startPoint: start?.oid ?? null }, options));
      if (failure === null && checkout) void this.checkout(path, String(name));
      return failure;
    },
  }, this.context.t());

  private renameBranch = (path: string, name: string) => openForm({
    title: this.t('modal.renameBranch'),
    fields: [{ name: 'name', label: this.t('modal.name'), value: name, required: true, transform: branchName }],
    confirmLabel: this.t('modal.rename'),
    submit: async values => values.name === name ? null
      : this.inForm(options => this.operate(path, this.t('modal.renameBranch'), 'rename_branch', { old: name, new: values.name }, options)),
  }, this.context.t());

  /** An unmerged branch needs a second, explicit yes. */
  deleteBranch = async (path: string, name: string): Promise<void> => {
    if (!await this.confirm({ title: this.t('modal.deleteBranch'), message: this.t('toasts.confirmDeleteBranch', { name }), confirmLabel: this.t('common.delete'), danger: true })) return;
    const title = this.t('modal.deleteBranch'), done = this.t('toasts.branchDeleted', { name });
    let unmerged = false;
    await this.operate(path, title, 'delete_branch', { name, force: false }, {
      done,
      onError: text => {
        unmerged = /not fully merged/i.test(text);
        if (!unmerged) this.notify(failureReason(text), true);
      },
    });
    if (!unmerged) return;
    if ((this.context.ui()?.confirm.delete_remote_force ?? true) && !await this.confirm({
      title: this.t('modal.deleteBranchForce'), message: this.t('toasts.confirmForceDelete', { name }), confirmLabel: this.t('common.delete'), danger: true,
    })) return;
    await this.operate(path, title, 'delete_branch', { name, force: true }, { done });
  };

  /** Deletes the branch on the remote, and with `local` its local branch too. */
  private deleteRemoteBranch = async (path: string, branch: RemoteBranch, local: string | null = null): Promise<void> => {
    const { t } = this;
    const remote = `${branch.remote}/${branch.name}`;
    const title = t(local === null ? 'modal.deleteRemoteBranch' : 'modal.deleteBothBranches');
    let lost: number;
    try { lost = await this.invoke<number>('commits_only_on', { path, local, remote }); } catch (error) { return this.fail(error); }
    const hint = local === null ? t('modal.deleteRemoteBranchHint', { name: remote }) : t('modal.deleteBothBranchesHint', { local, remote });
    const warning = lost ? '\n\n' + t(lost === 1 ? 'modal.commitLost' : 'modal.commitsLost', { count: lost }) : '';
    if (!await this.confirm({ title, message: hint + warning, confirmLabel: t('common.delete'), danger: true })) return;
    await this.workspace.operate(path, title, async () => {
      // The remote first: when it refuses, nothing is deleted.
      const output = await this.invoke('delete_remote_branch', { path, remote: branch.remote, name: branch.name });
      if (local !== null) await this.invoke('delete_branch', { path, name: local, force: true });
      return output;
    }, { done: local === null ? t('toasts.branchDeleted', { name: remote }) : t('toasts.branchesDeleted', { local, remote }) });
  };

  /** Where a branch exists both here and on a remote, asks which to delete.
   * They belong together by name, not by tracking: a new branch often tracks
   * the main branch it started from. */
  private deleteItem(path: string, name: string, remote: RemoteBranch | undefined): MenuItem {
    const { t } = this;
    const repo = this.repo(path);
    const local = repo?.branches?.find(branch => branch.name === name);
    // Git keeps a branch that is checked out, here or in another worktree.
    const inUse = !!local?.is_current || !!repo?.worktrees?.some(worktree => worktree.branch === name);
    const onlyLocal = () => void this.deleteBranch(path, name);
    if (!remote) return { label: t('menu.delete'), danger: true, disabled: inUse, onPick: onlyLocal };
    const onlyRemote = () => void this.deleteRemoteBranch(path, remote);
    if (!local) return { label: t('menu.deleteRemote'), danger: true, onPick: onlyRemote };
    return {
      label: t('common.delete'), danger: true, children: [
        { label: t('menu.deleteOnlyLocal'), danger: true, disabled: inUse, onPick: onlyLocal },
        { label: t('menu.deleteOnlyRemote', { remote: remote.remote }), danger: true, onPick: onlyRemote },
        { label: t('menu.deleteBoth'), danger: true, disabled: inUse, onPick: () => void this.deleteRemoteBranch(path, remote, name) },
      ],
    };
  }

  branchMenu = (path: string, branch: Branch): MenuItem[] => {
    const { t } = this;
    const current = this.repo(path)?.status?.branch ?? null;
    const isHidden = this.repo(path)?.hidden.includes(branch.name);
    const upstream = branch.upstream ? splitRemoteRef(branch.upstream) : null;
    const remote = this.remoteFor(path, upstream?.remote ?? null);
    const candidates = this.repo(path)?.remoteBranches ?? [];
    const sameName = candidates.filter(other => other.name === branch.name);
    const start = { oid: branch.oid, label: branch.name };
    return [
      { label: t('menu.checkoutX', { name: branch.name }), hidden: branch.is_current, onPick: () => void this.checkout(path, branch.name) },
      { label: t('menu.pullFf'), hidden: !branch.is_current, disabled: !upstream, onPick: () => void this.pull(path) },
      { label: t(upstream ? 'menu.push' : 'menu.publish'), disabled: !remote, onPick: () => void this.pushBranch(path, branch) },
      { label: t('menu.pushAndPr', { name: branch.name }), disabled: !remote, onPick: () => void this.pushForReview(path, branch) },
      {
        label: t('menu.setUpstream'),
        children: candidates.length ? candidates.map(({ remote: name, name: short }) => ({
          label: `${name}/${short}`,
          onPick: () => void this.operate(path, t('menu.setUpstream'), 'set_upstream', { name: branch.name, upstream: `${name}/${short}` }),
        })) : [{ label: t('menu.noUpstreamCandidates'), disabled: true }],
      },
      ...this.combineItems(path, branch.name, branch.is_current ? null : current),
      { label: t('menu.createBranchHere'), sep: true, onPick: () => void this.createBranch(path, start) },
      { label: t('menu.createTagHere'), onPick: () => void this.createTag(path, start) },
      { label: t('menu.worktreeFromBranch'), onPick: () => void this.addWorktree(path, start) },
      { label: t('menu.explainBranch'), sep: true, onPick: () => void this.explain(path, branch.upstream ? `range:${branch.upstream}..${branch.name}` : `commit:${branch.oid}`, branch.name) },
      {
        label: t('menu.copy'), children: [
          { label: t('menu.copyBranchName'), onPick: () => this.copy(branch.name) },
          { label: t('menu.copyCommitSha'), onPick: () => this.copy(branch.oid) },
          { label: t('menu.copyBranchLink'), disabled: !remote || !upstream, onPick: () => this.copyLink(branchUrl(remote!, upstream!.branch)) },
        ],
      },
      { label: t(isHidden ? 'sidebar.showBranch' : 'sidebar.hideBranch'), onPick: () => this.workspace.setHidden(path, [branch.name], !isHidden) },
      { label: t('menu.rename'), sep: true, onPick: () => void this.renameBranch(path, branch.name) },
      this.deleteItem(path, branch.name, sameName.find(other => other.remote === upstream?.remote) ?? sameName.find(other => other.remote === 'origin') ?? sameName[0]),
    ];
  };

  /** Merge and rebase entries for `name` against the current branch. */
  private combineItems(path: string, name: string, current: string | null): MenuItem[] {
    if (!current) return [];
    const { t } = this;
    return [
      { label: t('menu.mergeIntoX', { source: name, target: current }), sep: true, onPick: () => void this.merge(path, name, name) },
      { label: t('menu.rebaseOntoX', { branch: current, target: name }), onPick: () => void this.rebaseOnto(path, name) },
      { label: t('menu.interactiveRebaseOntoX', { branch: current, target: name }), onPick: () => void this.rebaseInteractive(path, name) },
    ];
  }

  /** Pushes a branch, unless the remote has all of it, and starts its pull request. */
  pushForReview = async (path: string, branch: Branch): Promise<void> => {
    const upstream = branch.upstream ? splitRemoteRef(branch.upstream) : null;
    // A branch started from `origin/main` often follows that one. Pushing there
    // would skip the review, so it gets a place of its own.
    const own = upstream?.branch === branch.name ? upstream.remote : null;
    const stays = this.workspace.sameProfile();
    const there = own && this.repo(path)?.remoteBranches?.some(other => other.remote === own && other.name === branch.name);
    if (!own) { if (!await this.publish(path, branch.name)) return; }
    else if ((!there || branch.ahead > 0) && !await this.pushBranch(path, branch)) return;
    const remote = this.remoteFor(path, own);
    if (remote && await stays()) this.startPull(path, remote, branch.name);
  };

  /** Asks for the details here, or on the host's website when not connected. */
  private startPull(path: string, remote: Remote, branch: string): void {
    openCreatePull({
      shell: this.context.shell(), path, remote: remote.name, branch, ai: this.context.ai(),
      onUnsupported: () => this.openWeb(pullRequestUrl(remote, null, branch)),
      onCreated: (pr, target, host) => {
        this.notify(this.t('toasts.pullCreated', { n: pr.number }));
        // The panels list what is in the repository of `origin`.
        if (target.remote === 'origin') this.context.showPull({ repoPath: path, host, pr });
        else this.openWeb(pr.url);
      },
    });
  }

  remoteBranchMenu = (path: string, branch: RemoteBranch): MenuItem[] => {
    const { t } = this;
    const name = `${branch.remote}/${branch.name}`;
    const remote = this.remoteFor(path, branch.remote);
    const start = { oid: name, label: name };
    return [
      { label: t('menu.checkoutX', { name: branch.name }), onPick: () => void this.checkoutRemote(path, name) },
      ...this.combineItems(path, name, this.repo(path)?.status?.branch ?? null),
      { label: t('menu.createBranchHere'), sep: true, onPick: () => void this.createBranch(path, start) },
      { label: t('menu.openPullRequest'), disabled: !remote, onPick: () => this.startPull(path, remote!, branch.name) },
      { label: t('menu.copyBranchName'), sep: true, onPick: () => this.copy(name) },
      { label: t('menu.copyBranchLink'), disabled: !remote, onPick: () => this.copyLink(branchUrl(remote!, branch.name)) },
      { ...this.deleteItem(path, branch.name, branch), sep: true },
    ];
  };

  private copyLink = (url: string | null) => url === null ? this.notify(this.t('toasts.noWebPage'), true) : this.copy(url);

  // ---- commits ----

  commitMenu = (path: string, row: GraphRow): MenuItem[] => {
    const { t } = this;
    const { oid } = row;
    const branch = this.repo(path)?.status?.branch ?? null;
    const remote = this.remoteFor(path, null);
    const start = { oid, label: `${short(oid)} ${row.subject}` };
    return [
      { label: t('menu.checkoutCommit'), onPick: () => void this.checkout(path, oid) },
      { label: t('menu.createBranchHere'), onPick: () => void this.createBranch(path, start) },
      { label: t('menu.createTagHere'), onPick: () => void this.createTag(path, start) },
      { label: t('menu.worktreeFrom'), onPick: () => void this.addWorktree(path, start) },
      { label: t('menu.cherryPick'), sep: true, disabled: row.is_head, onPick: () => void this.cherryPick(path, oid) },
      { label: t('menu.mergeInto'), disabled: row.is_head, onPick: () => void this.merge(path, oid, short(oid)) },
      { label: branch ? t('menu.rebaseOnto', { branch }) : t('menu.rebaseOntoDetached'), disabled: !branch, onPick: () => void this.rebaseInteractive(path, oid) },
      { label: branch ? t('menu.resetTo', { branch }) : t('menu.resetToDetached'), children: this.resetItems(path, oid) },
      { label: t('menu.revertCommit'), onPick: () => void this.revert(path, oid, row.parents) },
      { label: t('menu.editCommitMessage'), hidden: !row.is_head, onPick: () => void this.editMessage(path, oid) },
      { label: t('menu.recomposeAi'), hidden: !row.is_head, onPick: () => void this.recompose(path, oid) },
      { label: t('menu.explainCommit'), sep: true, onPick: () => void this.explain(path, `commit:${oid}`, start.label) },
      {
        label: t('menu.copy'), children: [
          { label: t('menu.copyId'), onPick: () => this.copy(oid) },
          { label: t('menu.copyShortId'), onPick: () => this.copy(short(oid)) },
          { label: t('menu.copySummary'), onPick: () => this.copy(row.subject) },
          { label: t('menu.copyMessage'), onPick: () => void this.invoke<string>('commit_message', { path, oid }).then(this.copy, this.fail) },
          { label: t('menu.copyUrl'), disabled: !remote, onPick: () => this.copyLink(commitUrl(remote!, oid)) },
        ],
      },
    ];
  };

  /** Edits the message of `oid`, the checked-out commit. Staged files stay staged. */
  private amendMessage = (path: string, title: string, oid: string, message: string) => openForm({
    title,
    fields: [{ name: 'message', label: this.t('modal.message'), type: 'multiline', value: message, required: true }],
    confirmLabel: this.t('modal.amend'),
    submit: values => this.inForm(options => this.operate(path, title, 'commit', { message: values.message, amend: true, messageOnly: true, expectedHead: oid }, { ...options, index: true })),
  }, this.context.t());

  private async editMessage(path: string, oid: string): Promise<void> {
    try {
      await this.amendMessage(path, this.t('modal.editCommitMessage'), oid, await this.invoke<string>('commit_message', { path, oid }));
    } catch (error) { this.fail(error); }
  }

  private async recompose(path: string, oid: string): Promise<void> {
    const panel = this.askAi(this.t('modal.recomposeCommit'));
    try {
      const suggestion = await this.invoke<string>('ai_recompose_commit_message', { profile: this.profile, path, oid });
      if (!panel.open) return; // dismissed while the model was working
      panel.close();
      await this.amendMessage(path, this.t('modal.recomposeCommit'), oid, suggestion);
    } catch (error) {
      if (panel.open) panel.fail(String(error));
    }
  }

  private askAi = (title: string, subject?: string) => openExplanation({ title, subject, onCopy: this.copy, onLink: this.openWeb }, this.context.t());

  explain = async (path: string, target: string, subject: string): Promise<void> => {
    const panel = this.askAi(this.t('settings.ai.explainTitle'), subject);
    await this.invoke<string>('ai_explain_changes', { profile: this.profile, path, target }).then(panel.answer, error => panel.fail(String(error)));
  };

  /** Menu after dropping a branch chip on another branch or commit. */
  dropMenu = (path: string, source: DragEnd, target: DragEnd): MenuItem[] | null => {
    const { t } = this;
    const head = this.repo(path)?.status?.branch ?? null;
    const from = source.name!, onto = target.name;
    if (from === onto) return null;
    if (onto === null) {
      // A bare commit: only the current branch can move there.
      if (from !== head) return null;
      return [
        { label: t('menu.rebaseOntoX', { branch: from, target: short(target.oid) }), onPick: () => void this.rebaseOnto(path, target.oid) },
        { label: t('menu.interactiveRebaseOntoX', { branch: from, target: short(target.oid) }), onPick: () => void this.rebaseInteractive(path, target.oid) },
        { label: t('menu.resetTo', { branch: from }), sep: true, children: this.resetItems(path, target.oid) },
      ];
    }
    if (from === head) {
      const place = this.placeOnRemote(path, target);
      return [
        { label: t('menu.rebaseOntoX', { branch: from, target: onto }), onPick: () => void this.rebaseOnto(path, onto) },
        { label: t('menu.interactiveRebaseOntoX', { branch: from, target: onto }), onPick: () => void this.rebaseInteractive(path, onto) },
        ...this.receive(path, onto, target.kind, from),
        { label: t('menu.resetTo', { branch: from }), sep: true, children: this.resetItems(path, target.oid) },
        ...this.pushItems(path, from, place),
      ];
    }
    const place = this.placeOnRemote(path, source);
    if (onto === head) {
      return [
        { label: t('menu.fastForward', { target: onto, source: from }), onPick: () => void this.merge(path, from, from, true) },
        { label: t('menu.mergeIntoX', { source: from, target: onto }), onPick: () => void this.merge(path, from, from) },
        { label: t('menu.rebaseOntoX', { branch: onto, target: from }), onPick: () => void this.rebaseOnto(path, from) },
        ...this.pushItems(path, onto, place),
      ];
    }
    return this.receive(path, onto, target.kind, from);
  };

  /** Merges `from` into another branch: that one has to be checked out first. */
  private receive(path: string, onto: string, kind: string, from: string): MenuItem[] {
    if (kind !== 'branch') return [];
    const then = (next: () => Promise<unknown>) => async () => {
      const stays = this.workspace.sameProfile();
      await this.checkout(path, onto);
      if (this.repo(path)?.status?.branch === onto && await stays()) await next();
    };
    return [
      { label: this.t('menu.checkoutAndFastForward', { target: onto, source: from }), sep: true, onPick: () => void then(() => this.merge(path, from, from, true))() },
      { label: this.t('menu.checkoutAndMerge', { source: from, target: onto }), onPick: () => void then(() => this.merge(path, from, from))() },
    ];
  }

  private placeOnRemote(path: string, end: DragEnd): { remote: string; branch: string } | null {
    if (end.kind === 'remote') return splitRemoteRef(end.name!) as { remote: string; branch: string };
    const remote = this.remoteFor(path, null);
    return remote && { remote: remote.name, branch: end.name! };
  }

  /** Pushes the current branch under the name of another one. */
  private pushItems(path: string, branch: string, place: { remote: string; branch: string } | null): MenuItem[] {
    if (!place) return [];
    const label = `${place.remote}/${place.branch}`;
    return [{
      label: this.t('menu.pushTo', { branch, remote: label }), sep: true,
      onPick: () => void this.operate(path, this.t('repoHeader.push'), 'repo_push_head_to', { remote: place.remote, branch: place.branch }, { done: this.t('toasts.pushed') }),
    }];
  }

  // ---- tags ----

  createTag = (path: string, start?: { oid: string; label: string }) => openForm({
    title: this.t('modal.createTag'),
    message: this.t('modal.startingAt', { start: start?.label ?? 'HEAD' }),
    fields: [
      { name: 'name', label: this.t('modal.name'), placeholder: 'v1.0.0', required: true, transform: branchName },
      { name: 'message', label: this.t('modal.tagMessage'), hint: this.t('modal.tagMessageHint') },
    ],
    confirmLabel: this.t('common.create'),
    submit: ({ name, message }) => this.inForm(options => this.operate(path, this.t('modal.createTag'), 'repo_tag_create',
      { name, target: start?.oid ?? null, message: String(message).trim() || null, force: false }, options)),
  }, this.context.t());

  pushTags = (path: string) => this.operate(path, this.t('tabs.tags.pushAll'), 'repo_push_tags', { remote: null }, { done: this.t('toasts.tagsPushed') });

  tagMenu = (path: string, tag: Tag): MenuItem[] => {
    const { t } = this;
    const remote = this.remoteFor(path, null);
    const start = { oid: tag.name, label: tag.name };
    return [
      { label: t('menu.checkoutX', { name: tag.name }), onPick: () => void this.checkout(path, tag.name) },
      { label: t('menu.createBranchHere'), onPick: () => void this.createBranch(path, start) },
      {
        label: t('menu.pushTag'), disabled: !remote,
        onPick: () => void this.runPush(path, { remote: remote!.name, branch: `refs/tags/${tag.name}`, setUpstream: false }),
      },
      { label: t('menu.copyTagName'), sep: true, onPick: () => this.copy(tag.name) },
      { label: t('menu.delete'), sep: true, danger: true, onPick: () => void this.deleteTag(path, tag.name) },
    ];
  };

  private async deleteTag(path: string, name: string): Promise<void> {
    if (!await this.confirm({ title: this.t('tabs.tags.deleteTitle'), message: this.t('modal.deleteTagHint', { name }), confirmLabel: this.t('common.delete'), danger: true })) return;
    await this.operate(path, this.t('tabs.tags.deleteTitle'), 'repo_tag_delete', { name }, { done: this.t('toasts.tagDeleted', { name }) });
  }

  // ---- stashes ----

  stash = (path: string) => openForm({
    title: this.t('modal.stash'),
    message: this.t('modal.stashHint'),
    fields: [
      { name: 'message', label: this.t('modal.message'), placeholder: this.t('common.messageOptional') },
      { name: 'untracked', label: this.t('modal.stashUntracked'), type: 'checkbox', value: true },
    ],
    confirmLabel: this.t('tabs.changes.stash'),
    submit: ({ message, untracked }) => this.inForm(options => this.operate(path, this.t('tabs.changes.stash'), 'repo_stash_push',
      { message: String(message).trim() || null, untracked }, { ...options, done: this.t('toasts.stashed') })),
  }, this.context.t());

  applyStash = (path: string, stash: StashEntry, pop: boolean) =>
    this.operate(path, this.t(pop ? 'tabs.changes.stashPop' : 'tabs.changes.stashApply'), pop ? 'repo_stash_pop' : 'repo_stash_apply', { index: stash.index }, {
      done: this.t('toasts.stashApplied'), conflict: this.t(pop ? 'toasts.stashConflicts' : 'toasts.stoppedOnConflicts'),
    });

  private async dropStash(path: string, stash: StashEntry): Promise<void> {
    if (!await this.confirm({ title: this.t('modal.dropStash'), message: this.t('modal.dropStashHint', { subject: stash.subject }), confirmLabel: this.t('tabs.changes.stashDrop'), danger: true })) return;
    await this.operate(path, this.t('modal.dropStash'), 'repo_stash_drop', { index: stash.index }, { done: this.t('toasts.stashDropped') });
  }

  stashMenu = (path: string, stash: StashEntry): MenuItem[] => [
    { label: this.t('menu.stashPop'), onPick: () => void this.applyStash(path, stash, true) },
    { label: this.t('menu.stashApply'), onPick: () => void this.applyStash(path, stash, false) },
    { label: this.t('menu.stashDrop'), sep: true, danger: true, onPick: () => void this.dropStash(path, stash) },
  ];

  // ---- worktrees and submodules ----

  addWorktree = (path: string, start?: { oid: string; label: string }) => openForm({
    title: this.t('modal.addWorktree'),
    message: this.t('modal.startingAt', { start: start?.label ?? 'HEAD' }),
    fields: [
      { name: 'dir', label: this.t('modal.worktreeFolder'), hint: this.t('modal.worktreeFolderHint'), required: true, browse: () => this.invoke<string | null>('pick_folder') },
      { name: 'branch', label: this.t('modal.worktreeBranch'), hint: this.t('modal.worktreeBranchHint'), transform: branchName },
    ],
    confirmLabel: this.t('common.add'),
    submit: ({ dir, branch }) => this.inForm(options => this.operate(path, this.t('modal.addWorktree'), 'repo_worktree_add',
      { dir: String(dir).trim(), branch: branch || null, base: start?.oid ?? null, detach: false }, { ...options, done: this.t('toasts.worktreeAdded') })),
  }, this.context.t());

  pruneWorktrees = (path: string) => this.operate(path, this.t('tabs.worktrees.prune'), 'repo_worktree_prune', {}, { done: this.t('toasts.worktreesPruned') });

  worktreeMenu = (path: string, worktree: Worktree): MenuItem[] => [
    { label: this.t('menu.openWorktree'), onPick: () => void this.workspace.open(worktree.path) },
    { label: this.t('menu.copyPath'), onPick: () => this.copy(worktree.path) },
    { label: this.t('tabs.worktrees.prune'), hidden: !worktree.prunable, onPick: () => void this.pruneWorktrees(path) },
    { label: this.t('menu.removeWorktree'), sep: true, danger: true, disabled: worktree.is_main, onPick: () => void this.removeWorktree(path, worktree) },
  ];

  /** Uncommitted work inside the worktree needs a second yes. */
  private async removeWorktree(path: string, worktree: Worktree): Promise<void> {
    const title = this.t('menu.removeWorktree'), done = this.t('toasts.worktreeRemoved');
    if (!await this.confirm({ title, message: this.t('modal.removeWorktreeHint', { dir: worktree.path }), confirmLabel: this.t('common.remove'), danger: true })) return;
    let dirty = false;
    await this.operate(path, title, 'repo_worktree_remove', { dir: worktree.path, force: false }, {
      done,
      onError: text => {
        dirty = /contains modified or untracked files/i.test(text);
        if (!dirty) this.notify(failureReason(text), true);
      },
    });
    if (!dirty || !await this.confirm({ title, message: this.t('modal.removeWorktreeDirty', { dir: worktree.path }), confirmLabel: this.t('modal.discardAndRemove'), danger: true })) return;
    await this.operate(path, title, 'repo_worktree_remove', { dir: worktree.path, force: true }, { done });
  }

  updateSubmodules = (path: string, submodule: string | null, remote = false) =>
    this.operate(path, this.t('tabs.submodules.updateAll'), 'repo_submodule_update', { submodule, init: true, remote, force: false }, { done: this.t('toasts.submodulesUpdated') });

  /** Opens a submodule beside its repository, after offering to download it. */
  openSubmodule = async (path: string, submodule: Submodule): Promise<void> => {
    if (submodule.state === 'uninitialized') {
      const agreed = await this.confirm({ title: this.t('tabs.submodules.downloadTitle'), message: this.t('tabs.submodules.downloadHint', { name: submodule.path }), confirmLabel: this.t('tabs.submodules.download') });
      if (!agreed || !await this.updateSubmodules(path, submodule.path)) return;
    }
    await this.workspace.open(`${path}/${submodule.path}`, path);
  };

  // ---- working changes ----

  /** To git, no names at all would mean every file. */
  private move = async (path: string, title: string, command: string, paths: string[]) =>
    paths.length > 0 && this.operate(path, title, command, { paths }, { changes: 'files', index: true });
  stage = (path: string, entries: ChangeEntry[]) => this.move(path, this.t('tabs.changes.stage'), 'stage_files', namesOn(entries, 'unstaged'));
  unstage = (path: string, entries: ChangeEntry[]) => this.move(path, this.t('tabs.changes.unstage'), 'unstage_files', namesOn(entries, 'staged'));
  applyHunk = (path: string, file: { path: string; side: ChangeSide }, index: number, hunk: DiffHunk) =>
    this.operate(path, this.t(file.side === 'staged' ? 'tabs.changes.unstageHunk' : 'tabs.changes.stageHunk'), file.side === 'staged' ? 'unstage_hunk' : 'stage_hunk',
      { file: file.path, hunkIndex: index, expectedHeader: hunk.header, expectedLines: hunk.lines }, { changes: 'files', index: true });

  /** Whether it must not touch files in the folder now, because the index still
   * changes. It does not wait: what is written until its turn would be lost, or
   * a step before it could fail. */
  private refused = (path: string, key: 'toasts.discardBusy' | 'toasts.resolveBusy'): boolean => {
    const changes = this.workspace.indexChanges(path);
    if (!changes.length) return false;
    // One that is over counts until its failure was told.
    const running = changes.filter(change => !change.isOver);
    this.notify(this.t(key, { titles: (running.length ? running : changes).map(({ title }) => title).join(', ') }), true);
    return true;
  };

  discard = async (path: string, entries: ChangeEntry[]): Promise<void> => {
    if (!entries.length || this.refused(path, 'toasts.discardBusy')) return;
    const message = entries.length === 1 ? this.t('modal.discardFileHint', { file: entries[0].path }) : this.t('modal.discardAllHint', { n: entries.length });
    if (!await this.confirm({ title: this.t('modal.discard'), message, confirmLabel: this.t('modal.discardConfirm'), danger: true })) return;
    if (this.refused(path, 'toasts.discardBusy')) return;
    await this.workspace.operate(path, this.t('modal.discard'), async () => {
      const { all } = splitChanges(await this.invoke<Status>('repo_status', { path }));
      const now = new Map(all.map(entry => [entry.path, entry]));
      // One without changes by now has nothing to lose.
      const changed = entries.find(({ path, xy, origPath }) => now.has(path) && (now.get(path)!.xy !== xy || now.get(path)!.origPath !== origPath));
      if (changed) throw this.t('toasts.discardChanged', { file: changed.path });
      return this.invoke('discard_files', {
        path, tracked: namesOn(entries.filter(entry => entry.kind !== 'untracked'), 'unstaged'),
        untracked: entries.filter(entry => entry.kind === 'untracked').map(entry => entry.path),
      });
    }, { done: this.t('toasts.discarded'), changes: 'files', index: true });
  };

  changeMenu = (path: string, entry: ChangeEntry, side: ChangeSide): MenuItem[] => {
    const { t } = this;
    const conflicted = entry.kind === 'conflicted'; // only resolving it stages it
    const noDiffTool = entry.kind === 'untracked' || conflicted;
    return [
      { label: t('menu.stage'), hidden: conflicted || side !== 'unstaged' || !isUnstaged(entry), onPick: () => void this.stage(path, [entry]) },
      { label: t('menu.unstage'), hidden: conflicted || side !== 'staged' || !isStaged(entry), onPick: () => void this.unstage(path, [entry]) },
      { label: t('menu.openEditor'), sep: true, onPick: () => void this.openInEditor(path, entry) },
      { label: t('menu.openDiffTool'), disabled: noDiffTool, onPick: () => void this.openInDiffTool(path, entry, side) },
      { label: t('menu.copyPath'), onPick: () => this.copy(entry.path) },
      { label: t('menu.discardFile'), sep: true, danger: true, hidden: conflicted || side !== 'unstaged', onPick: () => void this.discard(path, [entry]) },
    ];
  };

  openInEditor = async (path: string, entry: ChangeEntry): Promise<void> => {
    try {
      const editor = await this.invoke<string>('open_file_in_editor', { path, file: entry.path });
      this.notify(this.t('tabs.changes.fileOpenedInEditor', { path: entry.path, editor }));
    } catch (error) { this.fail(error); }
  };
  openInDiffTool = async (path: string, entry: ChangeEntry, side: ChangeSide): Promise<void> => {
    try {
      const tool = await this.invoke<string>('open_in_diff_tool', { path, file: entry.path, staged: side === 'staged' });
      this.notify(this.t('tabs.changes.diffOpenedInTool', { path: entry.path, tool }));
    } catch (error) { this.fail(error); }
  };

  /** One at a time: a second press would mean the files that the first leaves.
   * `all` is what the button said it stages when nothing is staged. */
  commit = async (path: string, all: ChangeEntry[] = []): Promise<boolean> => {
    const { drafts } = this.context;
    if (drafts.get(path).committing) return false;
    drafts.setCommitting(path, true);
    try { return await this.makeCommit(path, all); }
    finally { drafts.setCommitting(path, false); }
  };

  /** Commits what is staged once the files on their way to or from there have
   * arrived. */
  private makeCommit = async (path: string, all: ChangeEntry[]): Promise<boolean> => {
    const { drafts, workspace } = this.context;
    const { draft } = drafts.get(path);
    const before = workspace.indexChanges(path), stays = workspace.sameProfile();
    const status = this.repo(path)?.status, waited = this.repo(path)?.stopped ?? null;
    if (!draft.summary.trim()) {
      this.notify(this.t('toasts.commitEmpty'), true);
      return false;
    }
    // Asks while the settings are not known.
    const gates = this.context.ui()?.confirm ?? { amend: true, detached_head_commit: true, default_branch_commit: false };
    if (draft.amend && gates.amend && !await this.confirm({ title: this.t('modal.confirmAmend'), message: this.t('toasts.confirmAmend') })) return false;
    if (status && !status.branch && gates.detached_head_commit
      && !await this.confirm({ title: this.t('modal.confirmDetached'), message: this.t('toasts.confirmDetached') })) return false;
    if (status && (status.branch === 'main' || status.branch === 'master') && gates.default_branch_commit
      && !await this.confirm({ title: this.t('modal.confirmDefaultBranch'), message: this.t('toasts.confirmDefaultBranch', { branch: status.branch }) })) return false;
    // A commit from a terminal may have come while somebody read the question.
    const now = drafts.get(path).draft;
    if (draft.amend && !(now.amend && now.head === draft.head)) {
      this.notify(this.t('toasts.amendOutdated'), true);
      return false;
    }
    const dropped = this.t('toasts.commitDropped', { name: workspace.label(path) });
    const read = () => this.invoke<Status>('repo_status', { path });
    const committed = await workspace.operate(path, this.t('tabs.changes.commit'), async () => {
      const failed = before.find(change => change.failure !== null);
      if (failed) throw this.t('toasts.notCommitted', { reason: failureReason(failed.failure!) });
      let now = await read();
      // It would become another commit than the user has seen.
      const waits = await this.invoke<Stopped | null>('repo_stopped', { path });
      if (waits?.kind !== waited?.kind || waits?.oid !== waited?.oid) throw this.t('merge.stopped.changed');
      if (!draft.amend) {
        const { staged, unstaged } = splitChanges(now);
        const said = new Set(all.map(entry => entry.path));
        const paths = staged.length ? [] : namesOn(unstaged.filter(entry => said.has(entry.path)), 'unstaged');
        if (!staged.length && !paths.length && waits?.kind !== 'merge') throw this.t('toasts.stagedChanged');
        if (paths.length) {
          await this.invoke('stage_files', { path, paths });
          now = await read();
        }
      }
      // Git holds no lock until here, and staging can take long.
      if (status && (now.branch !== status.branch || !now.branch && now.head_oid !== status.head_oid)) throw this.t('toasts.otherCheckedOut');
      if (!await stays()) throw dropped;
      return this.invoke('commit', {
        path, message: joinMessage(draft), amend: draft.amend, signOff: draft.signOff,
        // Git has the last word: one nobody has told GitGud about yet stays too.
        ...(draft.amend && { expectedHead: draft.head ?? '' }),
      });
    }, { done: this.t('toasts.committed'), index: true, dropped });
    if (committed) drafts.committed(path, draft);
    return committed;
  };

  /** Has the AI write the message. What is typed so far goes along as notes. */
  writeMessage = async (path: string, scope: CommitScope): Promise<void> => {
    const { drafts } = this.context;
    const { profile } = this, request = drafts.startWriting(path);
    const before = this.workspace.indexChanges(path), stays = this.workspace.sameProfile();
    try {
      if (before.length) {
        // About the files that a commit would take by then.
        await this.workspace.waitFor(before);
        if (scope === 'all' && splitChanges(await this.invoke<Status>('repo_status', { path })).staged.length) scope = 'staged';
        if (!await stays()) drafts.finishWriting(path, request, null); // the other profile may have another AI
        if (drafts.get(path).writing !== request) return;
      }
      const message = await this.invoke<string>('ai_generate_commit_message', { profile, path, scope, draft: joinMessage(drafts.get(path).draft) });
      drafts.finishWriting(path, request, message);
    } catch (error) {
      if (drafts.finishWriting(path, request, null)) this.fail(error);
    }
  };
  headMessage = (path: string): Promise<string | null> => {
    const oid = this.repo(path)?.status?.head_oid;
    return oid ? this.invoke<string>('commit_message', { path, oid }).catch(() => null) : Promise.resolve(null);
  };

  /** All but accepting the file as it is write or delete it. */
  resolveConflict = async (path: string, file: ConflictFile, strategy: string, content?: string): Promise<boolean> =>
    (strategy === 'accept' || !this.refused(path, 'toasts.resolveBusy'))
      && this.operate(path, this.t('tabs.changes.conflicts'), 'repo_resolve_conflict', { file: file.path, strategy, content: content ?? null, stages: strategy === 'manual' ? file.stages : null }, { index: true });
  openInMergeTool = async (path: string, file: ConflictFile): Promise<void> => {
    try {
      this.notify(this.t('tabs.changes.toolLaunched', { tool: await this.invoke<string>('open_in_merge_tool', { path, file: file.path }) }));
    } catch (error) { this.fail(error); }
  };

  // ---- the rest of the toolbar ----

  applyPatch = async (path: string): Promise<void> => {
    try {
      const patchPath = await this.invoke<string | null>('pick_file');
      if (patchPath) await this.operate(path, this.t('menu.applyPatch'), 'apply_patch', { patchPath }, { done: this.t('toasts.patchApplied') });
    } catch (error) { this.fail(error); }
  };

  openExternally = (path: string, what: 'editor' | 'terminal' | 'explorer', editorProfile: string | null = null): void => {
    this.invoke('open_externally', { path, what, editorProfile }).catch(this.fail);
  };

  setAlias = async (path: string): Promise<void> => {
    const alias = await promptDialog({
      title: this.t('modal.aliasPrompt'), message: this.t('repoTabs.aliasPrompt'),
      value: this.workspace.store.get().tabs.find(tab => tab.path === path)?.alias ?? '',
    }, this.context.t());
    if (alias !== null) this.workspace.setAlias(path, alias.trim() || null);
  };

  /** Fetches or pulls every open repository, one after the other. */
  bulk = async (kind: 'fetch' | 'pull'): Promise<void> => {
    // A submodule stays on the commit its repository asks for.
    const tabs = this.workspace.store.get().tabs.filter(tab => !tab.parent);
    const failures: string[] = [], stays = this.workspace.sameProfile();
    let begun = false;
    for (const { path } of tabs) {
      // The others would be asked with the logins of the next profile.
      if (!await stays()) {
        if (!begun) this.notify(this.t('toasts.otherProfile'), true);
        return;
      }
      begun = true;
      await this.workspace.operate(path, this.t(kind === 'fetch' ? 'repoHeader.fetch' : 'repoHeader.pull'),
        () => this.invoke<OpOutput>(kind === 'fetch' ? 'fetch_remote' : 'pull_repo', kind === 'fetch' ? { path, remote: null } : { path }),
        { onError: text => failures.push(`${this.workspace.label(path)}: ${failureReason(text)}`) });
    }
    const ok = tabs.length - failures.length;
    const fetching = kind === 'fetch';
    if (!failures.length) this.notify(this.t(fetching ? 'toasts.bulkFetchAllOk' : 'toasts.bulkPullAllOk', { ok }));
    else this.notify(this.t(fetching ? 'toasts.bulkFetchPartial' : 'toasts.bulkPullPartial', { ok, total: tabs.length, fail: failures[0] })
      + (failures.length > 1 ? this.t('toasts.more', { n: failures.length - 1 }) : ''), true);
  };
}
