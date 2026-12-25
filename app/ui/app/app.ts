import type { Backend } from './backend';
import { Commands } from './commands';
import { Drafts, joinMessage, splitMessage } from './drafts';
import { History } from './history';
import { resolveLocale, translator } from './i18n';
import { Interfaces } from './interfaces';
import { bugReport } from './links';
import { News } from './news';
import { Notices, type Notice } from './notices';
import { Store } from './store';
import { Sync, type Fetched } from './sync';
import { broughtBack } from './stopped';
import type { BroughtBack, UiSettings } from './types';
import { uiState } from './ui-state';
import { Workspace, type RepoTab } from './workspace';
import { confirmDialog, openAbout, showToast } from '../features/overlays/overlays';
import type { RepoLibrary } from '../features/repositories/library';
import type { FocusItem } from '../features/pull-requests/FocusFeed';
import type { PullJump, PullRequest } from '../shared/hosting';
import { inWords, OF_THE_ACTIVE_PROFILE } from '../shared/refusals';
import type { HostStatus } from '../shared/repoItems';
import type { Shell, ToastAction } from '../shared/shell';
import { forgetUnsent } from '../shared/unsent';

export type Profile = { id: string; name: string; color: string; git_name: string; git_email: string };
export type ProfileDraft = Omit<Profile, 'id'>;
export type SettingsTab = 'profile' | 'general' | 'edit' | 'tools' | 'ai' | 'integrations';
export type RepoDialogTab = 'find' | 'clone';

type Session = { tabs: RepoTab[]; active: string | null };
type Settings = { ui: UiSettings; ai?: { active: string | null }; session?: Session | null };
type ProfileList = { active: string; profiles: Profile[] };

export type AppState = {
  /** False until settings, profile and tabs are restored. */
  ready: boolean;
  ui: UiSettings | null;
  locale: string;
  profiles: Profile[];
  profile: string;
  switching: boolean;
  library: RepoLibrary;
  settingsTab: SettingsTab | null;
  repoDialog: RepoDialogTab | null;
  focusMode: boolean;
  terminalOpen: boolean;
  outputOpen: boolean;
  reflogOpen: boolean;
  /** Bumped when accounts or servers change, so panels reload. */
  revision: number;
  /** Bumped when lists from a hosting provider should look for news. */
  poll: number;
  /** Per repository, how the last look at its remotes went. */
  fetched: Record<string, Fetched>;
  /** Name of the AI provider in use. */
  ai: string | null;
  /** Which trackers this profile is connected to. */
  trackers: { jira: boolean; trello: boolean };
  pullJump: PullJump | null;
  /** Set once the update check has answered. */
  version: string | null;
  about: { version: string; system: string } | null;
  update: { version: string; url: string | null; installable: boolean } | null;
  /** How far the download of the update is, in percent. */
  downloading: number | null;
};

const MINUTE = 60_000, UPDATE_WAIT = 4 * 60 * MINUTE, SETTINGS_RETRY = 5_000;
/** What `install_update` answers while GitGud cannot end. */
const UPDATE_REFUSED: Record<string, string> = { 'busy: git': 'toasts.updateBusy', 'busy: sign-in': 'toasts.updateSignIn', 'busy: request': 'toasts.updateRequest', 'busy: switch': 'interface.changing' };
/** What the update commands answer when something went wrong: a name for it, and mostly a reason. */
const UPDATE_ERROR = /^update: (\w+)(?:: ([^]*))?$/;
/** How long a folder may take to open before others go on without it. One on a network that is gone takes minutes. */
const OPENING = 10_000;
/** Until tabs that could not be saved are tried again: at first, and at most. */
const SESSION_RETRY = 800, SESSION_LONGEST_RETRY = MINUTE / 2;
/** How long an answer about updates may take before native is offered anyway. */
const UPDATE_FIRST = 10_000;
/** Set by the core when it ended without having saved all tabs and settings. */
const UNSAVED_KEY = 'gg.unsaved';
/** The version last told about, so that it is told once. */
const TOLD_KEY = 'gg.update.told';
/** More than this at once become a single notice. */
const LISTED = 5;

/** The work itself goes on when the time is up. */
function inTime<T>(work: Promise<T>, instead: T): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => resolve(instead), OPENING);
    work.then(resolve, reject).finally(() => clearTimeout(timer));
  });
}

const EMPTY_LIBRARY: RepoLibrary = { favorites: [], recent: [], discovered: null };

/** Application state and the services behind the interface. */
export class App {
  readonly store = new Store<AppState>({
    ready: false, ui: null, locale: resolveLocale(null), profiles: [], profile: 'default', switching: false,
    library: EMPTY_LIBRARY, settingsTab: null, repoDialog: null, focusMode: false, terminalOpen: false, outputOpen: false,
    reflogOpen: false, revision: 0, poll: 0, fetched: {}, ai: null, trackers: { jira: false, trello: false }, pullJump: null, version: null, about: null, update: null, downloading: null,
  });
  readonly workspace: Workspace;
  readonly history: History;
  readonly drafts = new Drafts();
  readonly notices = new Notices();
  readonly interfaces: Interfaces;
  readonly news: News;
  readonly commands: Commands;
  readonly sync: Sync;
  /** Bumped per profile: answers for the previous one are dropped. */
  private generation = 0;
  /** Version the backend holds ready to install. */
  private downloaded: string | null = null;
  /** False until the tabs of the active profile are restored. Saving any
   * before would replace those. */
  private loaded = false;
  /** Set while the profiles or settings cannot be loaded, which is told only once. */
  private loadRetry: ReturnType<typeof setTimeout> | undefined;
  /** The profile that was active at the start, once it is known. */
  private first = this.store.get().profile;
  /** The tabs as the backend has them; empty when that is not known. */
  private savedSession = '';
  private sessionQueued = false;
  private savingSession: Promise<void> | null = null;
  /** Tries in a row that failed. */
  private sessionFailures = 0;
  private sessionRetry: ReturnType<typeof setTimeout> | undefined;
  /** Done once what starts of GitGud asked for so far is in front or could not be opened. */
  private asked = Promise.resolve();
  /** The profile whose preferences `ui` are. */
  private uiProfile = this.store.get().profile;
  private translate = translator(this.store.get().locale);
  /** The profile that shows is on its way out, and the backend may have the next one. */
  private leaving = false;

  readonly backend: Backend;

  constructor({ invoke, listen }: Backend) {
    const backend = this.backend = {
      listen,
      invoke: async <T>(command: string, args?: Record<string, unknown>) => {
        if (OF_THE_ACTIVE_PROFILE.has(command)) {
          // One that is not remembered changes no list.
          if (this.leaving && args?.remember !== false) throw this.t('toasts.otherProfile');
          // Another one may be chosen before it arrives. None is known at first.
          const { ui, profile } = this.store.get();
          args = { ...args, profile: ui ? profile : null };
        }
        return invoke<T>(command, args).catch(error => { throw inWords(error, this.translate); });
      },
    };
    this.workspace = new Workspace(backend, this.notify, () => this.t('toasts.otherProfile'));
    this.interfaces = new Interfaces({ backend, notices: this.notices, t: () => this.translate, notify: this.notify, confirm: options => this.commands.confirm(options),
      hasUnsaved: () => this.commands.hasUnsaved(), mayLose: () => this.commands.mayLose(), leave: this.settle });
    this.history = new History(this.store, this.workspace);
    this.commands = new Commands({
      backend, workspace: this.workspace, drafts: this.drafts, notify: this.notify, t: () => this.translate, ui: () => this.store.get().ui, fetched: path => this.sync.fetched(path), kept: this.tellKept,
      profile: () => this.store.get().profile, ai: () => this.store.get().ai, shell: this.shell,
      showPull: jump => { this.news.known(jump.repoPath, 'pulls', jump.pr.number); this.store.set(({ poll }) => ({ poll: poll + 1, pullJump: jump })); },
    });
    const minutes = () => this.store.get().switching ? 0 : this.store.get().ui?.sync.minutes ?? 0;
    this.news = new News({
      backend,
      profile: () => minutes() ? this.store.get().profile : null,
      paths: () => this.workspace.store.get().tabs.map(tab => tab.path),
      wants: kind => this.store.get().ui!.notify[kind],
      found: (path, kind, items) => {
        const about = { path, repo: this.workspace.label(path) };
        if (items.length > LISTED) this.notices.add({ kind, ...about, count: items.length });
        else for (const { number, title, author, url } of items) this.notices.add({ kind: kind === 'pulls' ? 'pull' : 'issue', ...about, number, title, author: author.login, url });
      },
    });
    this.sync = new Sync({
      backend, workspace: this.workspace, minutes,
      report: (path, fetched) => this.store.set(state => ({ fetched: { ...state.fetched, [path]: fetched } })),
      poll: () => { this.store.set(({ poll }) => ({ poll: poll + 1 })); void this.news.look(); },
      arrived: (path, upstream, count) => { if (this.store.get().ui?.notify.commits) this.notices.add({ kind: 'commits', path, repo: this.workspace.label(path), upstream, count }); },
    });
    this.workspace.store.subscribe(() => { this.queueSession(); this.settleCommits(); this.settleAmending(); });
  }

  get t() { return this.translate; }
  /** Errors can be read again later; they were seen, so they do not count as unread. */
  notify = (message: string, isError = false, action?: ToastAction): void => {
    showToast(message, isError, this.translate, action);
    if (isError) this.notices.add({ kind: 'error', text: message }, true);
  };
  fail = (error: unknown): void => this.notify(String(error), true);

  /** Capabilities for the self-contained panels. */
  shell = (): Shell => ({
    profile: this.store.get().profile, t: this.translate, invoke: this.backend.invoke, toast: this.notify,
    confirm: options => confirmDialog(options, this.translate),
    openSettings: tab => this.store.set({ settingsTab: tab as SettingsTab }),
    formatTime: iso => this.formatTime(new Date(iso).getTime() / 1000),
  });

  formatTime = (seconds: number): string => {
    const date = new Date((Number.isFinite(seconds) ? seconds : 0) * 1000);
    if (this.store.get().ui?.display.author_date === 'absolute') return date.toLocaleString();
    const minutes = Math.floor((Date.now() - date.getTime()) / 60000);
    if (minutes < 1) return this.t('common.justNow');
    if (minutes < 60) return this.t('common.mAgo', { n: minutes });
    if (minutes < 60 * 24) return this.t('common.hAgo', { n: Math.floor(minutes / 60) });
    const days = Math.floor(minutes / (60 * 24));
    return days < 30 ? this.t('common.dAgo', { n: days }) : date.toLocaleDateString();
  };

  // ---- start ----

  async start(): Promise<void> {
    const { listen, invoke } = this.backend;
    void listen<{ path: string; only_files: boolean; ago: number }>('gud://fs-changed', payload => {
      if (payload?.path) void this.workspace.changed(payload.path, payload.only_files, payload.ago);
    });
    void listen<{ path: string }>('cli://open-repo', payload => { if (payload?.path) void this.openAsked([payload.path]); });
    void listen('gud://settings-damaged', () => void this.tellDamaged());
    void listen('gud://accounts-changed', this.accountsChangedElsewhere);
    void invoke<AppState['about']>('about').then(about => this.store.set({ about }), () => {});
    await this.load();
    this.store.set({ ready: true });
    this.sync.start();
    this.tellUnsaved();
    void this.tellFailedInterface();
    // Launched with repositories (command line or gitgud:// links).
    await this.openAsked(invoke<string[]>('take_pending_open').catch(() => []));
  }

  /** One after another: the tabs come in the order asked for, and the last one that opens stays in front. Loading them holds up nothing, and a folder that does not answer only for a while. */
  private openAsked(paths: string[] | Promise<string[]>): Promise<void> {
    return this.asked = this.asked.then(async () => { for (const path of await paths) await inTime(this.openShown(path), undefined); });
  }

  /** Resolves once the repository shows, or cannot be opened. Switching the
   * profile gives up what is opening, but whoever asked for it still waits. */
  private async openShown(path: string): Promise<void> {
    for (;;) {
      await this.switched();
      const isSameProfile = this.sameProfile();
      const opened = await new Promise<boolean>(resolve => void this.openRepo(path, () => resolve(true)).then(resolve));
      await this.switched();
      if (opened || isSameProfile()) return;
    }
  }

  /** Resolves while no switch of the profile is under way. */
  switched(): Promise<void> { return this.when(({ switching }) => !switching); }

  private when(is: (state: AppState) => boolean): Promise<void> {
    return new Promise(resolve => {
      const check = () => { if (is(this.store.get())) { stop(); resolve(); } };
      const stop = this.store.subscribe(check);
      check();
    });
  }

  /** The backend gets all the user did, as this interface is about to end. It
   * must not cut a git command short. What does not answer is not waited for:
   * leaving may be what helps. */
  private settle = async (): Promise<void> => {
    const check = () => { if (this.isWorking()) throw 'busy: git'; };
    check();
    await inTime(this.asked, undefined);
    await inTime(this.saveSession(), undefined);
    check();
  };

  /** Whether git works in a repository, or is about to: a commit has steps
   * between which the backend knows of nothing. */
  private isWorking(): boolean {
    return Object.values(this.workspace.store.get().repos).some(repo => repo.busy.length) || Object.values(this.drafts.store.get()).some(({ committing }) => committing);
  }

  private tellUnsaved(): void {
    if (!uiState.get(UNSAVED_KEY)) return;
    uiState.set(UNSAVED_KEY, null);
    this.warn(this.t('toasts.unsavedAtEnd'));
  }

  private async tellFailedInterface(): Promise<void> {
    const known = await this.interfaces.look();
    if (known?.running === 'web' && known.chosen === 'native' && known.failure) this.warn(this.t('interface.failed', { reason: known.failure }));
  }

  /** Loads the profiles and the active one. Its files may be out of reach for
   * a while; GitGud can be used meanwhile, but saves nothing. */
  private async load(): Promise<void> {
    clearTimeout(this.loadRetry);
    try {
      const { active, profiles } = await this.backend.invoke<ProfileList>('list_profiles');
      if (!this.store.get().ui) this.first = active;
      this.store.set({ profiles, profile: active });
      await this.loadProfile();
    } catch (error) {
      if (!this.loadRetry) this.warn(this.t('toasts.settingsUnread', { error: String(error) }));
      this.loadRetry = setTimeout(() => void this.load(), SETTINGS_RETRY);
      return;
    }
    this.loadRetry = undefined;
    void this.tellDamaged();
  }

  /** Loads the active profile's preferences, repositories and tabs. */
  private async loadProfile(): Promise<void> {
    const generation = ++this.generation;
    this.loaded = false;
    this.notices.load(this.store.get().profile);
    const settings = await this.backend.invoke<Settings>('get_settings');
    if (generation !== this.generation) return;
    this.uiProfile = this.store.get().profile;
    this.applyUi(settings.ui);
    this.store.set({ ai: settings.ai?.active ?? null });
    void this.loadSaved();
    void this.loadTrackers();
    const session: Session = settings.session ?? { tabs: [], active: null };
    await this.restoreTabs(session, generation);
    if (generation !== this.generation) return;
    this.savedSession = JSON.stringify(session);
    clearTimeout(this.sessionRetry);
    this.sessionFailures = 0;
    this.loaded = true;
    this.queueSession(); // others may be open by now
  }

  private async restoreTabs(session: Session, generation: number): Promise<void> {
    const opened = await Promise.all(session.tabs.map(async tab => {
      try {
        // One that does not answer keeps its tab.
        const opening = this.backend.invoke<{ path: string }>('open_repo', { path: tab.path, remember: false });
        return { ...tab, path: (await inTime(opening, tab)).path };
      } catch { return null; } // moved or deleted since
    }));
    if (generation !== this.generation) return;
    const tabs = opened.filter(tab => tab !== null);
    for (const tab of tabs) this.workspace.addTab(tab);
    const active = opened[session.tabs.findIndex(tab => tab.path === session.active)]?.path;
    if (active && !this.workspace.store.get().active) void this.workspace.open(active);
    void this.news.look();
    if (tabs.length < session.tabs.length) this.notify(this.t('toasts.tabsMissing', { n: session.tabs.length - tabs.length }), true);
  }

  /** Settings that are gone without anybody having asked. */
  private async tellDamaged(): Promise<void> {
    const files = await this.backend.invoke<{ file: string; copy: string }[]>('take_damaged_settings').catch(() => []);
    for (const { file, copy } of files) this.warn(this.t('toasts.settingsDamaged', { file, copy }));
  }

  /** An error that stays unread, as a toast is easily missed at the start. */
  private warn(text: string): void {
    this.notify(text, true);
    this.notices.add({ kind: 'error', text });
  }

  /** Saves the tabs as soon as the code that changes them is done. Waiting any
   * longer would lose the last change when the window closes. */
  private queueSession(): void {
    if (this.sessionQueued) return;
    this.sessionQueued = true;
    queueMicrotask(() => {
      this.sessionQueued = false;
      // While switching, the tabs and the profile do not belong together.
      if (this.loaded && !this.store.get().switching) void this.saveSession();
    });
  }

  /** Resolves when the tabs are saved as they are by then, or could not be. */
  private saveSession(): Promise<void> {
    return this.savingSession ??= Promise.resolve().then(() => this.writeSession());
  }

  /** One at a time: an older answer must not replace a newer one on disk. */
  private async writeSession(): Promise<void> {
    clearTimeout(this.sessionRetry);
    try {
      while (this.loaded) {
        const { tabs, active } = this.workspace.store.get();
        const session: Session = { tabs, active };
        const text = JSON.stringify(session);
        if (text === this.savedSession) return;
        this.savedSession = ''; // also after a failure: the backend may keep them, and save them at the end
        await this.backend.invoke('set_session', { session, profile: this.store.get().profile });
        this.savedSession = text;
        this.sessionFailures = 0;
      }
    } catch (error) {
      if (!this.sessionFailures) this.fail(error); // once is enough
      this.sessionRetry = setTimeout(() => this.queueSession(), Math.min(SESSION_RETRY * 2 ** this.sessionFailures++, SESSION_LONGEST_RETRY));
    } finally {
      this.savingSession = null; // at once, or a change right now would wait for the next one
    }
  }

  // ---- preferences ----

  private applyUi(ui: UiSettings): void {
    const locale = resolveLocale(ui.locale);
    this.translate = translator(locale);
    document.documentElement.lang = locale;
    this.store.set({ ui, locale });
  }

  /** Applies at once and saves; a failed save puts the old value back. */
  async updateUi(change: (ui: UiSettings) => void): Promise<void> {
    const before = this.store.get().ui;
    if (!before) return;
    const ui = structuredClone(before), profile = this.uiProfile;
    change(ui);
    this.applyUi(ui);
    try {
      // Only what differs is saved; another window may have changed the rest.
      const saved = await this.backend.invoke<UiSettings>('set_ui_settings', { profile, before, ui });
      if (this.store.get().ui === ui) this.applyUi(saved);
    } catch (error) {
      if (this.store.get().ui === ui) this.applyUi(before);
      this.fail(error);
    }
  }

  // ---- profiles ----

  private async mutateProfiles(command: string, args: Record<string, unknown>): Promise<ProfileList> {
    const list = await this.backend.invoke<ProfileList>(command, args);
    this.store.set({ profiles: list.profiles });
    return list;
  }

  createProfile = async (draft: ProfileDraft): Promise<void> => {
    const known = new Set(this.store.get().profiles.map(profile => profile.id));
    const { profiles } = await this.mutateProfiles('create_profile', { draft });
    const created = profiles.find(profile => !known.has(profile.id));
    if (!created) return;
    this.forgetProfile(created.id);
    await this.switchProfile(created.id);
  };
  updateProfile = async (id: string, draft: ProfileDraft): Promise<void> => {
    await this.mutateProfiles('update_profile', { id, draft });
  };
  deleteProfile = async (id: string): Promise<void> => {
    await this.mutateProfiles('delete_profile', { id });
    this.forgetProfile(id);
  };
  /** Older versions use the id of a deleted profile again, and the new one must not inherit from it. */
  private forgetProfile(id: string): void {
    forgetUnsent(id);
    this.notices.forget(id);
    this.news.forget(id);
  }

  /** Tells later whether the profile of now is the active one then. Also works
   * before any is loaded. */
  sameProfile = (): (() => boolean) => {
    const { ui, profile } = this.store.get();
    return () => this.store.get().profile === (ui ? profile : this.first);
  };

  switchProfile = async (id: string): Promise<void> => {
    if (id === this.store.get().profile || this.store.get().switching) return;
    await this.saveSession();
    this.store.set({ switching: true });
    this.leaving = true;
    try {
      await this.workspace.leaveProfile(() => this.backend.invoke('switch_profile', { id }));
      this.generation++;
      this.loaded = false;
      await this.workspace.reset();
      this.history.clear();
      this.store.set(({ revision }) => ({
        profile: id, library: EMPTY_LIBRARY, focusMode: false, terminalOpen: false, outputOpen: false, reflogOpen: false,
        repoDialog: null, pullJump: null, trackers: { jira: false, trello: false }, revision: revision + 1,
      }));
      this.leaving = false;
      await this.load();
    } catch (error) {
      this.fail(error);
    } finally {
      this.leaving = false;
      this.store.set({ switching: false });
      this.queueSession();
    }
  };

  // ---- repositories ----

  openRepo = async (path: string, onShown?: () => void): Promise<boolean> => {
    // Not after loading: whatever is opened meanwhile has to stay.
    const opened = await this.workspace.open(path, null, () => {
      this.store.set({ repoDialog: null, focusMode: false, settingsTab: null });
      onShown?.();
    });
    void this.loadSaved();
    return opened;
  };

  pickRepo = async (): Promise<void> => {
    const picked = await this.backend.invoke<string | null>('pick_folder').catch(error => { this.fail(error); return null; });
    if (picked) await this.openRepo(picked);
  };

  private async loadSaved(): Promise<void> {
    if (this.leaving) return; // they could be those of the next one
    const generation = this.generation;
    try {
      const [recent, favorites] = await Promise.all([this.backend.invoke<string[]>('list_recent'), this.backend.invoke<string[]>('list_favorites')]);
      if (generation === this.generation) this.store.set(({ library }) => ({ library: { ...library, recent, favorites } }));
    } catch (error) { this.fail(error); }
  }

  /** Looks for repositories on disk, next to the ones already known. */
  findRepos = async (): Promise<void> => {
    const generation = this.generation;
    const discovered = await this.backend.invoke<RepoLibrary['discovered']>('list_repos').catch(error => { this.fail(error); return []; });
    if (generation === this.generation) this.store.set(({ library }) => ({ library: { ...library, discovered } }));
  };

  changeSaved = async (command: 'add_favorite' | 'remove_favorite' | 'remove_recent' | 'reorder_favorites', args: Record<string, unknown>): Promise<void> => {
    await this.backend.invoke(command, args).catch(this.fail);
    await this.loadSaved();
  };
  setFavorite = (path: string, favorite: boolean) => this.changeSaved(favorite ? 'add_favorite' : 'remove_favorite', { path });

  // ---- integrations ----

  private async loadTrackers(): Promise<void> {
    const generation = this.generation, { profile } = this.store.get();
    const [jira, trello] = await Promise.all(['jira_token_status', 'trello_token_status'].map(command => this.backend.invoke<boolean>(command, { profile }).catch(() => false)));
    if (generation === this.generation) this.store.set({ trackers: { jira, trello } });
  }

  accountsChanged = (): void => {
    this.store.set(({ revision }) => ({ revision: revision + 1 }));
    void this.loadTrackers();
  };

  /** By another program, which can have chosen another AI too. */
  private accountsChangedElsewhere = (): void => {
    const generation = this.generation, { profile } = this.store.get();
    this.accountsChanged();
    void this.backend.invoke<{ active: string | null }>('ai_get_config', { profile })
      .then(({ active }) => { if (generation === this.generation) this.store.set({ ai: active }); }, () => {});
  };

  jumpToPull = async (item: FocusItem): Promise<void> => {
    if (!await this.openRepo(item.repo_path)) return;
    this.store.set({ focusMode: false, pullJump: { repoPath: item.repo_path, host: item.host, pr: item.pr } });
  };

  showAbout = (): void => openAbout(this.store.get().about, this.commands.openWeb, () => void this.reportProblem(), this.t);
  private async reportProblem(): Promise<void> {
    const problems = await this.backend.invoke<string>('recent_problems').catch(() => '');
    this.commands.openWeb(bugReport(this.store.get().about, problems));
  }

  /** Commits that have been pulled are no news any more. */
  private settleCommits(): void {
    const { repos } = this.workspace.store.get();
    this.notices.setRead(true, notice => {
      if (notice.kind !== 'commits') return false;
      const status = repos[notice.path]?.status;
      return status?.upstream === notice.upstream && status.behind === 0;
    });
  }

  /** Amending is meant for the commit that was the last one when it was ticked.
   * After another one, made in a terminal or while GitGud was closed, it would
   * replace the wrong one. */
  private settleAmending(): void {
    for (const [path, { status }] of Object.entries(this.workspace.store.get().repos)) {
      const { amend, head } = this.drafts.get(path).draft;
      if (!status || !amend || head === (status.head_oid ?? undefined)) continue;
      this.drafts.change(path, { amend: false });
      if (head) void this.dropMessageOf(path, head);
    }
  }
  /** Clears the message that ticking "Amend" had loaded, unless it was changed. */
  private async dropMessageOf(path: string, oid: string): Promise<void> {
    const message = await this.backend.invoke<string>('commit_message', { path, oid }).catch(() => null);
    if (message !== null && joinMessage(this.drafts.get(path).draft) === joinMessage(splitMessage(message))) this.drafts.change(path, { summary: '', description: '' });
  }

  /** Tells of a copy that was made before something was ended. */
  private tellKept = (path: string, copy: string, hasPlace: boolean): void => {
    if (hasPlace) this.notify(this.t('notices.kept'), false, { label: this.t('notices.bringBack'), title: this.t('notices.bringBackTitle'), act: () => void this.bringBack(path, copy) });
    this.notices.add({ kind: 'kept', path, repo: this.workspace.label(path), copy }, hasPlace);
  };
  /** Asks for a folder and puts such a copy into a new one inside of it. The
   * repository does not have to be open. */
  bringBack = async (path: string, copy: string): Promise<void> => {
    const stays = this.workspace.sameProfile();
    try {
      const into = await this.backend.invoke<string | null>('pick_folder');
      if (into === null) return;
      if (!await stays()) throw this.t('toasts.otherProfile');
      this.notify(broughtBack(await this.backend.invoke<BroughtBack>('repo_kept_bring_back', { path, id: copy, into }), this.t));
    } catch (error) { this.fail(error); }
  };

  openNotice = async (notice: Notice): Promise<void> => {
    this.notices.setRead(true, item => item.id === notice.id);
    if (notice.kind === 'error' || notice.kind === 'kept') return;
    if (notice.kind === 'update') return this.installUpdate();
    if (notice.kind === 'native') return this.interfaces.show();
    if (notice.kind === 'issue') return this.commands.openWeb(notice.url);
    if (!await this.openRepo(notice.path) || notice.kind !== 'pull') return;
    // Merged or closed since: its page tells more than the list of open ones.
    const { profile } = this.store.get();
    const host = await this.backend.invoke<HostStatus>('integrations_status', { profile, path: notice.path }).then(status => status.host).catch(() => null);
    const open = host ? await this.backend.invoke<PullRequest[]>('repo_pulls', { host, stateFilter: 'open', limit: 50 }).catch(() => []) : [];
    // The remote can be another repository by now, which has its own.
    const pr = open.find(other => other.number === notice.number && other.url === notice.url);
    if (host && pr) this.store.set({ pullJump: { repoPath: notice.path, host, pr } });
    else this.commands.openWeb(notice.url);
  };

  /** Looks soon after the start and then every few hours, because many people
   * leave GitGud open for days. */
  watchForUpdates(): void {
    let last = -Infinity;
    const look = async () => {
      if (!navigator.onLine || this.store.get().downloading !== null || Date.now() - last < UPDATE_WAIT) return;
      if (await this.checkForUpdates(false)) last = Date.now();
    };
    const first = new Promise<void>(answered => setTimeout(() => void look().finally(answered), 3000));
    setInterval(look, 10 * MINUTE);
    const late = new Promise<void>(resolve => setTimeout(resolve, UPDATE_FIRST));
    void Promise.all([this.when(({ ready }) => ready), Promise.race([first, late])]).then(this.interfaces.offer);
  }

  /** False when there was no answer. */
  checkForUpdates = async (announce: boolean): Promise<boolean> => {
    try {
      const info = await this.backend.invoke<{ current: string; latest: string | null; url: string | null; installable: boolean }>('check_for_updates');
      this.store.set({ version: info.current, update: info.latest ? { version: info.latest, url: info.url, installable: info.installable } : null });
      this.notices.setRead(true, notice => notice.kind === 'update' && notice.version !== info.latest);
      if (info.latest && uiState.get(TOLD_KEY) !== info.latest) {
        uiState.set(TOLD_KEY, info.latest);
        this.notices.add({ kind: 'update', version: info.latest });
      }
      if (announce && !info.latest) this.notify(this.t('settings.general.updateLatestToast', { version: info.current }));
      return true;
    } catch (error) {
      if (announce) this.updateFailed(error); // nobody asked for the others, so they stay quiet
      return false;
    }
  };

  private updateFailed(error: unknown): void {
    const [, name, reason = ''] = UPDATE_ERROR.exec(String(error)) ?? [];
    if (name) this.notify(this.t('updateError.' + name, { reason }), true); else this.fail(error);
  }

  /** Downloads first and asks then: work goes on meanwhile, and the restart
   * comes when it suits. */
  installUpdate = async (): Promise<void> => {
    const { update, downloading } = this.store.get();
    if (!update || downloading !== null) return;
    if (!update.installable) { this.commands.openWeb(update.url); return; }
    this.store.set({ downloading: 0 });
    let stop = () => {};
    let version = this.downloaded;
    try {
      if (version !== update.version) {
        stop = await this.backend.listen<{ received: number; total: number | null }>('update-progress',
          ({ received, total }) => { if (total) this.store.set({ downloading: Math.min(100, Math.floor(received / total * 100)) }); });
        version = this.downloaded = await this.backend.invoke<string>('download_update');
      }
    } catch (error) {
      this.updateFailed(error);
      return;
    } finally {
      stop();
      this.store.set({ downloading: null });
    }
    if (!await this.commands.confirm({ title: this.t('modal.updateReady', { version }), message: this.t('modal.updateReadyHint'), confirmLabel: this.t('modal.updateInstall') })) return;
    if (!await this.commands.mayLose()) return;
    // The installer closes the app, and must not cut a git command short.
    if (this.isWorking()) { this.notify(this.t('toasts.updateBusy')); return; }
    await this.backend.invoke('install_update').catch(error => {
      // The backend also knows of clones, prompts and sign-ins.
      const busy = UPDATE_REFUSED[String(error)];
      if (busy) this.notify(this.t(busy)); else this.updateFailed(error);
    });
  };
}
