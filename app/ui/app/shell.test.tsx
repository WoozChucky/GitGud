import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Avatars } from '../features/graph/avatars';
import { TerminalSessions } from '../features/terminal/sessions';
import { mount, unmount } from '../mount';
import { $, click, createHost, deferred, press, settle, texts, type } from '../test-utils';
import { App } from './app';
import { splitChanges } from './changes';
import { AppProvider } from './context';
import { KEY_FOR_OTHER_SERVER, OTHER_ACCOUNT, OTHER_CONFLICT } from '../shared/refusals';
import { done, fakeBackend, hostOf, oid } from './fake-backend';
import { Shell } from './Shell';
import { uiState } from './ui-state';

vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
HTMLCanvasElement.prototype.getContext = (() => new Proxy({}, { get: () => () => ({}), set: () => true })) as never;
Element.prototype.scrollIntoView = () => {};

let host: ReturnType<typeof createHost>;
let fake: ReturnType<typeof fakeBackend>;
let app: App;

/** Mounts the interface, which has loaded nothing yet. */
async function show() {
  await uiState.load(fake.backend);
  app = new App(fake.backend);
  const services = { app, avatars: new Avatars(fake.backend.invoke), terminals: new TerminalSessions(fake.backend, () => app.t) };
  act(() => mount(host.host, <AppProvider services={services}><Shell/></AppProvider>));
}
/** `start` is done once everything is loaded. */
async function boot(start: () => Promise<void> = () => act(() => app.start()), then: () => Promise<unknown> = settle) {
  await show();
  await start();
  await then();
}
/** As if a token for the host of `origin` was saved in every profile. */
const connected = () => { fake.handlers.integrations_status = ({ profile }) => ({ provider: 'github', repo: null, has_token: true, host: hostOf(profile) }); };
const open = async (path: string) => { await act(() => app.openRepo(path)); await settle(); };
const labelled = (label: string, root: ParentNode = document) => root.querySelector<HTMLElement>(`[aria-label="${label}"]`)!;
const row = (label: string) => [...document.querySelectorAll<HTMLElement>('.side-row')].find(node => node.querySelector('.side-label')?.textContent === label)!;
const menu = (target: Element) => act(async () => { target.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5 })); });
const pick = async (label: string) => { await click([...document.querySelectorAll('[role="menuitem"]')].find(item => item.textContent === label)!); await settle(); };
const dblclick = (target: Element) => act(async () => { target.dispatchEvent(new MouseEvent('dblclick', { bubbles: true })); });
const tabs = () => texts('.repo-tab-name');
const activeTab = () => $('.repo-tab.active .repo-tab-name')?.textContent ?? null;

beforeEach(() => {
  localStorage.clear();
  host = createHost();
  fake = fakeBackend();
});
afterEach(async () => {
  await settle();
  host.dispose();
  expect(fake.state.unexpected).toEqual([]);
});

describe('opening a repository', () => {
  it('leaves its dialog at once and what is opened while it loads alone', async () => {
    await boot();
    const status = deferred<unknown>(), answer = fake.handlers.repo_status;
    fake.handlers.repo_status = () => status.promise;
    act(() => app.store.set({ repoDialog: 'find' }));
    let opening!: Promise<boolean>;
    await act(async () => { opening = app.openRepo('/src/alpha'); });
    await settle();
    expect(app.store.get().repoDialog).toBeNull();
    act(() => app.store.set({ settingsTab: 'general' }));
    fake.handlers.repo_status = answer;
    await act(async () => { status.resolve(answer({ path: '/src/alpha' })); await opening; });
    expect(app.store.get().settingsTab).toBe('general');
  });
});

describe('a repository closed while git works in it', () => {
  it('loads when it is opened again', async () => {
    await boot();
    await open('/src/alpha');
    const fetched = deferred<void>();
    fake.handlers.fetch_remote = () => fetched.promise;
    await act(async () => { void app.commands.fetch('/src/alpha'); });
    await act(() => app.workspace.close('/src/alpha'));
    await act(async () => fetched.resolve());
    await settle();
    await open('/src/alpha');
    expect(app.workspace.repo('/src/alpha')!.status?.branch).toBe('main');
  });
});

describe('after a restart', () => {
  /** With nothing in localStorage, where drafts must not be anyway. */
  const restart = async () => {
    act(() => unmount(host.host));
    localStorage.clear();
    await boot();
    await open('/src/alpha');
  };
  const summary = () => $<HTMLInputElement>('#commit-summary');

  it('an unfinished commit message is still there, and gone after the commit', async () => {
    fake.state.entries = [{ Modified: { path: 'a.ts', xy: 'M.' } }];
    await boot();
    await open('/src/alpha');
    await type(summary(), 'Half done');
    await type($<HTMLTextAreaElement>('#commit-description'), 'Because');
    act(() => app.drafts.change('/src/alpha', { signOff: true }));
    await restart();
    expect([summary().value, $<HTMLTextAreaElement>('#commit-description').value]).toEqual(['Half done', 'Because']);
    await open('/src/beta');
    expect(summary().value).toBe('');
    await open('/src/alpha');
    await act(() => app.commands.commit('/src/alpha'));
    expect(fake.calls('commit')[0]).toMatchObject({ message: 'Half done\n\nBecause', signOff: true });
    // Signing off is a habit, not part of one message.
    expect(fake.state.remembered.values['gg.draft./src/alpha']).toEqual({ summary: '', description: '', amend: false, signOff: true });
    act(() => app.drafts.change('/src/alpha', { signOff: false }));
    expect(fake.state.remembered.values).not.toHaveProperty(['gg.draft./src/alpha']);
    await restart();
    expect(summary().value).toBe('');
  });

  it('a draft that makes no sense is left out', async () => {
    fake.state.remembered.values = { 'gg.draft./src/alpha': { summary: 5, amend: 'yes', description: 'Kept' }, 'gg.draft./src/beta': 'x' };
    await boot();
    expect(app.drafts.get('/src/alpha').draft).toEqual({ summary: '', description: 'Kept', amend: false, signOff: false });
    expect(app.drafts.get('/src/beta').draft.summary).toBe('');
  });

  it('the layout of each repository and of the window is still there', async () => {
    const saved = (key: string) => fake.state.remembered.values[key];
    fake.handlers.commit_file_sides = () => { throw 'not needed'; };
    await boot();
    await open('/src/alpha');
    await click($('#rp-changes .segment .seg-btn:last-child'));
    expect(saved('gg.rpView./src/alpha')).toBe('tree');
    await menu(row('tree'));
    await pick('Hide in graph');
    expect(saved('gg.hiddenBranches./src/alpha')).toEqual(['feat/tree']);
    await click($(`[data-oid="${oid(2)}"]`));
    await settle();
    await click($('.detail-file-row'));
    const sideBySide = () => $('#diff-surface .surface-head > .seg-btn').getAttribute('aria-pressed');
    expect(sideBySide()).toBe('false');
    await click($('#diff-surface .surface-head > .seg-btn'));
    expect(saved('gg.diff.sideBySide')).toBe(1);

    vi.spyOn(TerminalSessions.prototype, 'attach').mockImplementation(() => {});
    act(() => app.store.set({ terminalOpen: true }));
    const handle = $('#terminal-resize');
    handle.setPointerCapture = () => {};
    const drag = (event: string, clientY: number) => act(async () => { handle.dispatchEvent(new MouseEvent(event, { bubbles: true, clientY })); });
    await drag('pointerdown', 500);
    await drag('pointermove', 450);
    expect(saved('gg.terminal.height')).toBeUndefined(); // once, at the end
    await drag('pointerup', 450);
    expect(saved('gg.terminal.height')).toBe(310);

    await restart();
    expect($('#rp-changes .segment .seg-btn.active').textContent).toBe('Tree');
    expect(fake.calls('repo_graph').at(-1)).toMatchObject({ path: '/src/alpha', exclude: ['feat/tree'] });
    act(() => app.store.set({ terminalOpen: true }));
    expect($('#terminal-panel').style.height).toBe('310px');
    await click($(`[data-oid="${oid(2)}"]`));
    await settle();
    await click($('.detail-file-row'));
    expect(sideBySide()).toBe('true');
  });

  describe('amending', () => {
    const amend = () => $<HTMLInputElement>('#commit-options input');
    const restartAt = async (head: string) => {
      const status = fake.handlers.repo_status;
      fake.handlers.repo_status = args => ({ ...status(args) as object, head_oid: head });
      await restart();
      return [amend().checked, summary().value, $<HTMLTextAreaElement>('#commit-description').value];
    };
    beforeEach(async () => {
      await boot();
      await open('/src/alpha');
      await click(amend());
      await settle();
      expect([amend().checked, summary().value]).toEqual([true, 'Message of 1']);
    });

    it('goes on with the same commit', async () => {
      await type(summary(), 'Better');
      expect(await restartAt(oid(1))).toEqual([true, 'Better', 'Body']);
    });
    it('is off after another commit, and its message is gone', async () => {
      expect(await restartAt(oid(7))).toEqual([false, '', '']);
      expect(fake.state.remembered.values).not.toHaveProperty(['gg.draft./src/alpha']);
    });
    it('is off after another commit, but what was typed stays', async () => {
      await type(summary(), 'Better');
      expect(await restartAt(oid(7))).toEqual([false, 'Better', 'Body']);
      expect(fake.state.remembered.values['gg.draft./src/alpha']).toEqual({ summary: 'Better', description: 'Body', amend: false, signOff: false });
    });

    describe('while its question is open', () => {
      const ask = async () => {
        fake.handlers.commit = () => null;
        act(() => app.store.set(({ ui }) => ({ ui: ui && { ...ui, confirm: { ...ui.confirm, amend: true } } })));
        await type(summary(), 'Better');
        await click($('#btn-commit'));
        expect($('.gg-modal-card').textContent).toContain('Amend');
      };
      const agree = async () => { await click($('.gg-modal-card .btn-primary')); await settle(); };

      it('names the commit it is meant for', async () => {
        await ask();
        await agree();
        expect(fake.calls('commit')).toEqual([{ path: '/src/alpha', message: 'Better\n\nBody', amend: true, signOff: false, expectedHead: oid(1) }]);
      });
      it('does not replace a commit that has come since', async () => {
        await ask();
        const status = fake.handlers.repo_status;
        fake.handlers.repo_status = args => ({ ...status(args) as object, head_oid: oid(7) });
        await act(async () => fake.emit('gud://fs-changed', { path: '/src/alpha', only_files: false, ago: 0 }));
        await settle();
        await agree();
        expect(fake.calls('commit')).toEqual([]);
        expect($('#toast.error').textContent).toBe('There is a newer commit by now, so nothing was amended.');
        expect([amend().checked, summary().value]).toEqual([false, 'Better']);
      });
    });
  });

  it('a new profile has no notices of a deleted one with the same name', async () => {
    fake.handlers.create_profile = ({ draft }) => fake.state.profiles = { ...fake.state.profiles, profiles: [...fake.state.profiles.profiles, { ...draft, id: 'work' }] };
    fake.state.remembered.values = { 'gg.notices.work': [{ kind: 'error', text: 'x', id: 'error:x', at: 1, read: false }], 'gg.news.work': { '/a': { pulls: 3 } } };
    await boot();
    await act(() => app.deleteProfile('work'));
    expect([fake.state.remembered.values, localStorage.getItem('gg.notices.work'), localStorage.getItem('gg.news.work')])
      .toEqual([{ 'gg.notices.default': [] }, null, null]);
    // Left by a version that did not clean up.
    act(() => uiState.set('gg.notices.work', [{ kind: 'error', text: 'x', id: 'error:x', at: 1, read: false }]));
    await act(() => app.createProfile({ name: 'Work', color: '', git_name: '', git_email: '' }));
    expect(app.store.get().profile).toBe('work');
    expect(app.notices.store.get().items).toEqual([]);
  });
});

describe('repositories GitGud is started with', () => {
  it('all open, and the last one is in front, also when another start comes in between', async () => {
    const waiting = deferred<string[]>();
    fake.handlers.take_pending_open = () => waiting.promise;
    await show();
    let started!: Promise<void>;
    await act(async () => { started = app.start(); });
    await settle();
    await act(async () => fake.emit('cli://open-repo', { path: '/src/gamma' }));
    await act(async () => { waiting.resolve(['/src/alpha', '/src/beta/sub']); await started; });
    await settle();
    expect(tabs()).toEqual(['alpha', 'beta', 'gamma']);
    expect(activeTab()).toBe('gamma');
    await act(async () => fake.emit('cli://open-repo', { path: '/src/beta' }));
    await settle();
    expect(activeTab()).toBe('beta');
    expect(fake.calls('take_pending_open')).toHaveLength(1);
  });

  it('keep the order they were asked for in, however long one takes to open', async () => {
    const alpha = deferred<void>(), answer = fake.handlers.open_repo;
    fake.handlers.take_pending_open = () => ['/src/alpha', '/src/beta'];
    fake.handlers.open_repo = async args => { if (args.path === '/src/alpha') await alpha.promise; return answer(args); };
    await show();
    let started!: Promise<void>;
    await act(async () => { started = app.start(); });
    await settle();
    await act(async () => fake.emit('cli://open-repo', { path: '/src/gamma' }));
    await settle();
    await act(async () => { alpha.resolve(); await started; });
    await settle();
    expect(tabs()).toEqual(['alpha', 'beta', 'gamma']);
    expect(activeTab()).toBe('gamma');
  });

  it('leave the last one that opens in front when others cannot', async () => {
    fake.handlers.take_pending_open = () => ['/src/alpha', '/src/beta', '/src/gone'];
    await boot();
    expect(tabs()).toEqual(['alpha', 'beta']);
    expect(activeTab()).toBe('beta');
    await act(async () => { for (const path of ['/src/gamma', '/src/gone']) fake.emit('cli://open-repo', { path }); });
    await settle();
    expect(tabs()).toEqual(['alpha', 'beta', 'gamma']);
    expect(activeTab()).toBe('gamma');
  });

  it('do not wait until the ones before them have loaded', async () => {
    const alpha = deferred<void>(), answer = fake.handlers.repo_status;
    fake.handlers.take_pending_open = () => ['/src/alpha', '/src/beta'];
    fake.handlers.repo_status = async args => { if (args.path === '/src/alpha') await alpha.promise; return answer(args); };
    await boot();
    expect(tabs()).toEqual(['alpha', 'beta']);
    expect(activeTab()).toBe('beta');
    await act(async () => alpha.resolve());
    await settle();
    expect(activeTab()).toBe('beta');
  });

  it('do not wait for ever for a folder that does not answer', async () => {
    const [saved, slow] = [deferred<void>(), deferred<void>()], answer = fake.handlers.open_repo;
    const hanging: Record<string, Promise<void>> = { '/net/saved': saved.promise, '/net/slow': slow.promise };
    fake.handlers.open_repo = async args => { await hanging[args.path]; return answer(args); };
    fake.handlers.take_pending_open = () => ['/net/slow', '/src/alpha'];
    fake.state.sessions.default = { tabs: [{ path: '/src/beta', alias: null }, { path: '/net/saved', alias: 'Share' }], active: '/net/saved' };
    vi.useFakeTimers();
    try {
      const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
      await boot(() => act(async () => { void app.start(); }), () => pass(9_000));
      expect([app.store.get().ready, tabs()]).toEqual([false, []]);
      await pass(2_000);
      // Its tab is not lost, also not from the settings.
      expect([app.store.get().ready, tabs()]).toEqual([true, ['beta', 'Share']]);
      await pass(11_000);
      expect([tabs(), activeTab()]).toEqual([['beta', 'Share', 'alpha'], 'alpha']);
      expect(fake.state.sessions.default.tabs).toHaveLength(3);
      // Late, but there, and in nobody's way.
      await act(async () => { saved.resolve(); slow.resolve(); });
      await pass(100);
      expect([tabs(), activeTab()]).toEqual([['beta', 'Share', 'alpha', 'slow'], 'alpha']);
    } finally {
      vi.useRealTimers();
    }
  });

  it('open in the profile that is there when a switch is over', async () => {
    const [alpha, leaving] = [deferred<void>(), deferred<void>()], { open_repo, switch_profile } = fake.handlers;
    fake.handlers.open_repo = async args => { if (args.path === '/src/alpha') await alpha.promise; return open_repo(args); };
    fake.handlers.switch_profile = async args => { await leaving.promise; return switch_profile(args); };
    await boot();
    await act(async () => fake.emit('cli://open-repo', { path: '/src/alpha' }));
    let switching!: Promise<void>;
    await act(async () => { switching = app.switchProfile('work'); });
    await act(async () => { for (const path of ['/src/beta', '/src/gone']) fake.emit('cli://open-repo', { path }); });
    await act(async () => { leaving.resolve(); await switching; alpha.resolve(); });
    await settle();
    expect(app.store.get().profile).toBe('work');
    expect(tabs()).toEqual(['alpha', 'beta']);
    expect(activeTab()).toBe('beta');
    expect(fake.state.sessions.work.tabs.map((tab: { path: string }) => tab.path)).toEqual(['/src/alpha', '/src/beta']);
    // The first time belonged to the profile that was left.
    expect(fake.calls('open_repo').map(call => call.path)).toEqual(['/src/alpha', '/src/alpha', '/src/beta', '/src/gone']);
  });
});

describe('a damaged settings file', () => {
  const damaged = (name: string) => ({ file: `/conf/${name}.toml`, copy: `/conf/${name}.toml.broken` });
  const told = () => app.notices.store.get().items.map(notice => [notice.kind === 'error' && notice.text, notice.read]);

  it('is told about at the start and when the profile is switched, also after the toast is gone', async () => {
    fake.handlers.take_damaged_settings = () => [damaged('settings')];
    await boot();
    const text = 'GitGud could not read /conf/settings.toml and goes on without what was in it. A copy is in /conf/settings.toml.broken.';
    expect($('#toast.error').textContent).toBe(text);
    expect(told()).toEqual([[text, false]]);

    fake.handlers.take_damaged_settings = () => [damaged('work'), damaged('play')];
    await act(() => app.switchProfile('work'));
    await settle();
    expect(told()).toEqual([
      [expect.stringContaining('/conf/play.toml.broken'), false],
      [expect.stringContaining('/conf/work.toml.broken'), false],
    ]);
  });

  it('is told about at once when it was damaged while GitGud runs', async () => {
    await boot();
    fake.handlers.take_damaged_settings = () => [damaged('settings')];
    act(() => fake.emit('gud://settings-damaged', {}));
    await settle();
    expect($('#toast.error').textContent).toContain('/conf/settings.toml.broken');
    expect(told()).toHaveLength(1);
  });
});

describe('accounts that another program changed', () => {
  it('are asked for again wherever they show', async () => {
    await boot();
    fake.handlers.bitbucket_token_status = fake.handlers.azure_token_status = () => false;
    fake.handlers.hosting_servers = fake.handlers.oauth_client_ids = () => ({ github: null, gitlab: null });
    fake.handlers.jira_status = () => ({ site_url: null, email: null });
    fake.handlers.trello_status = () => ({ api_key: null });
    act(() => app.store.set({ settingsTab: 'integrations' }));
    await settle();
    fake.handlers.github_token_status = () => true;
    fake.handlers.hosting_servers = () => ({ github: 'https://other.invalid', gitlab: null });
    fake.handlers.ai_get_config = () => ({ providers: [], active: 'theirs', commit_message_model: null, explain_model: null, user_instructions: '' });
    act(() => fake.emit('gud://accounts-changed', {}));
    await settle();
    expect(document.body.textContent).toContain('https://other.invalid');
    expect(app.store.get().ai).toBe('theirs');

    act(() => app.store.set({ settingsTab: 'ai' }));
    await settle();
    fake.handlers.ai_get_config = () => ({ providers: [{ name: 'new', base_url: 'https://new.invalid', models: [], default_model: null, has_key: true, shares_key_with: null }], active: 'new', commit_message_model: null, explain_model: null, user_instructions: '' });
    act(() => fake.emit('gud://accounts-changed', {}));
    await settle();
    expect(document.body.textContent).toContain('https://new.invalid');
  });
});

describe('preferences', () => {
  it('are saved as what was changed, and show what others changed meanwhile', async () => {
    await boot();
    const before = structuredClone(app.store.get().ui)!;
    fake.handlers.set_ui_settings = ({ ui }) => ({ ...ui, locale: 'es' });
    await act(() => app.updateUi(ui => { ui.sync.minutes = 30; }));
    expect(fake.calls('set_ui_settings')).toMatchObject([{ profile: 'default', before: { sync: before.sync }, ui: { sync: { minutes: 30 } } }]);
    expect(app.store.get().ui).toMatchObject({ locale: 'es', sync: { minutes: 30 } });
    expect(document.documentElement.lang).toBe('es');
    await act(() => app.updateUi(ui => { ui.locale = 'en'; }));
  });

  it('keep a change that was made before the answer to the one before', async () => {
    await boot();
    const answers: (() => void)[] = [];
    fake.handlers.set_ui_settings = ({ ui }) => new Promise(done => answers.push(() => done(ui)));
    const both = [app.updateUi(ui => { ui.sync.minutes = 30; }), app.updateUi(ui => { ui.sync.minutes = 5; })];
    await settle();
    act(() => answers[0]());
    await settle();
    expect(app.store.get().ui?.sync.minutes).toBe(5);
    answers[1]();
    await act(() => Promise.all(both));
    expect(app.store.get().ui?.sync.minutes).toBe(5);
  });
});

describe('servers and keys', () => {
  const button = (card: string, text: string) => {
    const node = [...document.querySelectorAll('.set-card')].find(one => one.querySelector('strong')?.textContent === card)!;
    return [...node.querySelectorAll('button')].find(one => (one.textContent || one.title) === text);
  };
  const dialog = () => $('.gg-modal-card');
  const at = async (tab: 'integrations' | 'ai') => {
    await boot();
    act(() => app.store.set({ settingsTab: tab }));
    await settle();
  };
  let servers: { github: string | null; gitlab: string | null };
  let connected: boolean;
  beforeEach(() => {
    servers = { github: 'https://old.example', gitlab: null };
    connected = true;
    fake.handlers.github_token_status = () => connected;
    fake.handlers.bitbucket_token_status = fake.handlers.azure_token_status = () => false;
    fake.handlers.hosting_servers = () => servers;
    fake.handlers.oauth_client_ids = () => ({ github: null, gitlab: null });
    fake.handlers.jira_status = () => ({ site_url: null, email: null });
    fake.handlers.trello_status = () => ({ api_key: null });
    fake.handlers.hosting_set_server = ({ url }) => { servers.github = url; connected = false; };
  });
  const setServer = async (url: string) => {
    await click(button('GitHub', 'Server…')!);
    await type($<HTMLInputElement>('.gg-modal-card input'), url);
    await click($('.gg-modal-card .btn-primary'));
    await settle();
  };

  it('asks before the server of a connected host is changed, as the token goes', async () => {
    await at('integrations');
    await setServer('https://new.example');
    expect(dialog().textContent).toContain('Change the server of GitHub?');
    expect(fake.calls('hosting_set_server')).toEqual([]);
    await click($('.gg-modal-card .btn-danger'));
    await settle();
    expect(fake.calls('hosting_set_server')).toEqual([{ profile: 'default', provider: 'github', url: 'https://new.example' }]);
    expect(button('GitHub', 'Connect')).toBeDefined();
  });

  it('does nothing for the same server written in another way', async () => {
    await at('integrations');
    await setServer('HTTPS://OLD.example:443/');
    expect(document.querySelector('.gg-modal-card')).toBeNull();
    expect(fake.calls('hosting_set_server')).toEqual([]);
  });

  it('shows what is true after a failure', async () => {
    await at('integrations');
    fake.handlers.hosting_set_server = () => { connected = false; throw 'no room on the disk'; };
    await setServer('https://new.example');
    await click($('.gg-modal-card .btn-danger'));
    await settle();
    expect($('#toast.error').textContent).toBe('no room on the disk');
    expect(button('GitHub', 'Connect')).toBeDefined();
  });

  it('signs in with the browser only where that counts', async () => {
    connected = false;
    await at('integrations');
    expect(button('GitHub', 'Sign in with browser')).toBeUndefined();
    expect(button('GitLab', 'Sign in with browser')).toBeDefined();
  });

  const provider = (name: string, shares: string | null) => ({ name, base_url: 'https://ai.example/v1', models: [], default_model: null, has_key: true, shares_key_with: shares });
  const config = (...providers: ReturnType<typeof provider>[]) => ({ providers, active: null, commit_message_model: null, explain_model: null, user_instructions: '' });

  it('says which AI providers share a key, also before one is removed', async () => {
    fake.handlers.ai_get_config = () => config(provider('OpenAI', 'openai'), provider('openai', 'OpenAI'));
    await at('ai');
    const cards = [...document.querySelectorAll('.set-card')].map(card => card.textContent);
    expect(cards[0]).toContain('Shares one key with openai');
    expect(cards[1]).toContain('Shares one key with OpenAI');
    await click(button('OpenAI', 'Remove')!);
    expect(dialog().textContent).toContain('openai has the same one');
    await press(dialog(), 'Escape');
  });

  it('keeps the form when a key or a name is refused, and says why', async () => {
    fake.handlers.ai_get_config = () => config(provider('one', null));
    fake.handlers.ai_save_provider = () => { throw KEY_FOR_OTHER_SERVER; };
    await at('ai');
    await click(button('one', 'Edit')!);
    await type($<HTMLInputElement>('[role="dialog"] input[name="url"]'), 'https://new.example/v1');
    await click($('[role="dialog"] [type="submit"]'));
    await settle();
    expect($('[role="dialog"] [role="alert"]').textContent).toContain('Type the key for the new server.');
    expect($<HTMLInputElement>('[role="dialog"] input[name="url"]').value).toBe('https://new.example/v1');
    await press(dialog(), 'Escape');

    await click([...document.querySelectorAll('button')].find(node => node.textContent === 'Add provider')!);
    await type($<HTMLInputElement>('[role="dialog"] input[name="name"]'), 'one');
    await type($<HTMLInputElement>('[role="dialog"] input[name="url"]'), 'https://new.example/v1');
    await click($('[role="dialog"] [type="submit"]'));
    await settle();
    expect($('[role="dialog"] [role="alert"]').textContent).toContain('There is a provider named one already.');
    expect(fake.calls('ai_save_provider')).toHaveLength(1);
    await press(dialog(), 'Escape');
  });
});

describe('settings that cannot be loaded', () => {
  it('are asked for until they can, and nothing is saved before', async () => {
    const reason = '/conf/profiles.toml could not be read: in use';
    const tab = (path: string) => ({ path, alias: null });
    fake.state.profiles.active = 'work';
    fake.state.sessions.work = { tabs: [tab('/office/api'), tab('/office/web')], active: '/office/api' };
    const before = fake.state.sessions.work;
    const { list_profiles, get_settings } = fake.handlers;
    fake.handlers.list_profiles = fake.handlers.get_settings = () => { throw reason; };
    vi.useFakeTimers();
    try {
      const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
      await boot(() => act(async () => { void app.start(); await vi.advanceTimersByTimeAsync(100); }), () => pass(0));
      const told = () => app.notices.store.get().items.map(notice => [notice.kind === 'error' && notice.text, notice.read]);
      const text = 'GitGud could not load your settings and tabs. It keeps trying, and saves no settings until it can. ' + reason;
      expect($('#toast.error').textContent).toBe(text);
      expect(told()).toEqual([[text, false]]);

      // It can be used meanwhile.
      act(() => app.store.set({ settingsTab: 'general' }));
      await act(async () => { void app.openRepo('/src/alpha'); await vi.advanceTimersByTimeAsync(20_000); });
      expect([tabs(), activeTab()]).toEqual([['alpha'], 'alpha']);
      app.drafts.change('/src/alpha', { summary: 'New words', amend: true });
      await act(async () => { void app.commands.commit('/src/alpha'); });
      await press($('.gg-modal-card'), 'Escape');
      // Nor without a branch, where a commit is easily lost.
      const status = fake.handlers.repo_status;
      fake.handlers.repo_status = args => ({ ...status(args) as object, branch: null });
      await act(async () => { fake.emit('gud://fs-changed', { path: '/src/alpha', only_files: false, ago: 0 }); await vi.advanceTimersByTimeAsync(100); });
      app.drafts.change('/src/alpha', { amend: false });
      await act(async () => { void app.commands.commit('/src/alpha'); });
      expect($('.gg-modal-card').textContent).toContain('HEAD');
      await press($('.gg-modal-card'), 'Escape');
      expect(fake.calls('commit')).toEqual([]);
      fake.handlers.repo_status = status;
      fake.handlers.list_profiles = list_profiles;
      await pass(20_000);
      expect(fake.calls('set_session')).toEqual([]);
      expect(told()).toHaveLength(1);

      fake.handlers.get_settings = get_settings;
      await pass(5_000);
      expect($('.profile-name').textContent).toBe('Work');
      expect([tabs(), activeTab()]).toEqual([['alpha', 'api', 'web'], 'alpha']);
      expect(fake.state.sessions.work).toEqual({ tabs: [tab('/src/alpha'), ...before.tabs], active: '/src/alpha' });
      expect(fake.state.sessions.default).toBeNull();
      const { length } = fake.calls('get_settings');
      await pass(20_000);
      expect(fake.calls('get_settings')).toHaveLength(length);
      expect(told()).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it('keep the profile that was to be left', async () => {
    await boot();
    await open('/src/alpha');
    fake.handlers.switch_profile = () => { throw '/conf/profiles/work.toml could not be read: in use'; };
    await act(() => app.switchProfile('work'));
    await settle();
    expect($('#toast.error').textContent).toContain('work.toml');
    expect([$('.profile-name').textContent, tabs()]).toEqual(['Default', ['alpha']]);
    await open('/src/beta');
    expect(fake.state.sessions).toMatchObject({ default: { active: '/src/beta' }, work: null });
  });

  it.each([['comes', true], ['cannot come', false]])('read what happens meanwhile when the next one %s', async (_, comes) => {
    await boot();
    await open('/src/alpha');
    fake.state.sessions.work = { tabs: [{ path: '/src/alpha', alias: null }], active: '/src/alpha' };
    const slow = deferred<void>(), answer = fake.handlers.switch_profile;
    fake.handlers.switch_profile = async args => { await slow.promise; return answer(args); };
    let switched!: Promise<void>;
    await act(async () => { switched = app.switchProfile('work'); });
    await settle();
    const [branch, ...others] = fake.parts.branches({}) as Array<{ name: string }>;
    fake.parts.branches = () => [branch, ...others, { ...branch, name: 'meanwhile', is_current: false }];
    await act(async () => fake.emit('gud://fs-changed', { path: '/src/alpha', only_files: false, ago: 0 }));
    await settle();
    const known = () => app.workspace.repo('/src/alpha')!.branches?.map(one => one.name) ?? [];
    expect(known()).toContain('meanwhile');
    await act(async () => { comes ? slow.resolve() : slow.reject('work.toml is in use'); await switched; });
    await settle();
    expect([app.store.get().profile, known().includes('meanwhile')]).toEqual([comes ? 'work' : 'default', true]);
  });
});

describe('closing a repository', () => {
  it('also counts for one that is still opening by another name', async () => {
    await boot();
    await open('/src/alpha');
    await open('/src/beta');
    const slow = deferred<unknown>(), answer = fake.handlers.open_repo;
    fake.handlers.open_repo = () => slow.promise;
    let opening!: Promise<boolean>;
    await act(async () => { opening = app.openRepo('/src/alpha/sub'); });
    await act(() => app.workspace.close('/src/alpha'));
    await act(async () => { slow.resolve({ path: '/src/alpha', report: null }); expect(await opening).toBe(false); });
    expect([tabs(), activeTab()]).toEqual([['beta'], 'beta']);
    fake.handlers.open_repo = answer;
    await open('/src/alpha/sub');
    expect([tabs(), activeTab()]).toEqual([['beta', 'alpha'], 'alpha']);
  });
});

describe('left panel sections', () => {
  const isOpen = (id: string) => $('#section-' + id).classList.contains('open');
  const toggle = (id: string) => click($(`#section-${id} .side-toggle`));

  it('stay as each repository left them, also after a restart', async () => {
    await boot();
    await open('/src/alpha');
    await toggle('branches');
    await toggle('tags');
    await open('/src/beta');
    expect([isOpen('branches'), isOpen('tags')]).toEqual([true, false]);
    await toggle('remote');
    act(() => unmount(host.host));
    await boot();
    await open('/src/alpha');
    expect([isOpen('branches'), isOpen('tags'), isOpen('remote')]).toEqual([false, true, true]);
    await open('/src/beta');
    expect([isOpen('branches'), isOpen('tags'), isOpen('remote')]).toEqual([true, false, false]);
  });

  it('start the way the shared setting of earlier versions was', async () => {
    localStorage.setItem('gg.sections', '["tags"]');
    await boot();
    await open('/src/alpha');
    expect([isOpen('branches'), isOpen('tags')]).toEqual([false, true]);
  });
});

describe('issues of the host', () => {
  const heads = () => [...document.querySelectorAll('.side-section')].map(node => node.id).filter(id => id === 'section-issues');
  const on = async (provider: string | null) => {
    fake.handlers.integrations_status = () => ({ provider, repo: null, has_token: false });
    await boot();
    await open('/src/alpha');
  };
  it('has a section named after it', async () => {
    await on('codeberg');
    expect($('#section-issues .side-title').textContent).toBe('Codeberg issues');
  });
  it('calls them work items on Azure DevOps', async () => {
    await on('azure-devops');
    expect($('#section-issues .side-title').textContent).toBe('Azure work items');
  });
  it.each([[null], ['bitbucket']])('has none for %s', async provider => {
    await on(provider);
    expect(heads()).toEqual([]);
  });
});

describe('browser sign-in', () => {
  const button = (label: string) => [...document.querySelectorAll<HTMLElement>('[role="dialog"] button')].find(node => node.textContent === label)!;
  const start = async () => {
    fake.handlers.bitbucket_token_status = fake.handlers.azure_token_status = () => false;
    fake.handlers.hosting_servers = () => ({ github: null, gitlab: null });
    fake.handlers.oauth_client_ids = () => ({ github: 'old-id', gitlab: null });
    fake.handlers.jira_status = () => ({ site_url: null, email: null });
    fake.handlers.trello_status = () => ({ api_key: null });
    fake.handlers.oauth_cancel = fake.handlers.open_in_browser = fake.handlers.oauth_set_client_id = () => null;
    await boot();
    act(() => app.store.set({ settingsTab: 'integrations' }));
    await settle();
    await click([...document.querySelectorAll('.set-card button')].find(node => node.textContent === 'Sign in with browser')!);
    await settle();
  };
  const tell = () => act(async () => fake.emit('gud://sign-in', { provider: 'github', url: 'https://github.com/login/device', code: 'ABCD-1234' }));

  it('shows the code, opens the page and closes once approved', async () => {
    const login = deferred<string | null>();
    fake.handlers.oauth_login = () => login.promise;
    const copied = vi.fn(async () => {});
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: copied } });
    await start();
    await tell();
    expect($('#sign-in-code').textContent).toBe('ABCD-1234');
    await click(button('Copy code and open GitHub'));
    await settle();
    expect(fake.calls('open_in_browser')).toEqual([{ url: 'https://github.com/login/device' }]);
    expect(copied).toHaveBeenCalledWith('ABCD-1234');
    Reflect.deleteProperty(navigator, 'clipboard');
    await act(async () => login.resolve('ann'));
    await settle();
    expect($('#sign-in')).toBeNull();
    expect(document.body.textContent).toContain('Connected to GitHub as ann.');
    expect(fake.calls('oauth_cancel')).toEqual([]);
  });

  it('stops waiting when cancelled', async () => {
    fake.handlers.oauth_login = () => new Promise(() => {});
    await start();
    await tell();
    await click(button('Cancel'));
    await settle();
    expect($('#sign-in')).toBeNull();
    expect(fake.calls('oauth_cancel')).toHaveLength(1);
  });

  it('shows why it failed and lets a wrong client ID be replaced', async () => {
    let answer: () => unknown = () => { throw 'unknown client ID'; };
    fake.handlers.oauth_login = () => answer();
    await start();
    expect($('#sign-in [role="alert"]').textContent).toBe('unknown client ID');
    answer = () => new Promise(() => {});
    await click(button('Change client ID…'));
    await settle();
    expect($<HTMLInputElement>('[role="dialog"] input').value).toBe('old-id');
    await type($<HTMLInputElement>('[role="dialog"] input'), 'new-id');
    await click(button('Continue'));
    await settle();
    expect(fake.calls('oauth_set_client_id')).toEqual([{ profile: 'default', provider: 'github', id: 'new-id' }]);
    expect($('#sign-in [role="status"]')).not.toBeNull();
    await click(button('Cancel'));
    await settle();
  });
});

describe('settings', () => {
  it('belong to the profile, and any tab or the home button leaves them', async () => {
    await boot();
    await open('/src/alpha');
    await open('/src/beta');
    const settings = () => $('#settings-view') !== null;
    const toggle = () => click($('#topbar > [aria-pressed]:last-child'));
    await toggle();
    expect(settings()).toBe(true);
    expect(activeTab()).toBeNull();
    expect($('.set-applies').textContent).toContain('Default');
    await click($('.repo-tab:nth-child(2)'));
    expect([settings(), activeTab()]).toEqual([false, 'beta']);
    await toggle();
    await act(() => app.openRepo('/src/alpha'));
    expect([settings(), activeTab()]).toEqual([false, 'alpha']);
    await toggle();
    await toggle();
    expect(settings()).toBe(false);
    await toggle();
    await click($('.home-tab'));
    expect([settings(), $('.home-tab').className.includes('active')]).toEqual([false, true]);
  });
});

describe('repositories in the top bar', () => {
  it('opens each repository once, resolved to its root, and closes to the neighbour', async () => {
    await boot();
    expect(texts('.repo-item-name')).toEqual(['beta', 'alpha', 'gone', 'delta']);
    await act(async () => { void app.openRepo('/src/alpha'); void app.openRepo('/src/alpha'); });
    await settle();
    await open('/src/beta/sub');
    expect(tabs()).toEqual(['alpha', 'beta']);
    expect(activeTab()).toBe('beta');
    await click($('.repo-tab.active .repo-tab-close'));
    expect(activeTab()).toBe('alpha');
    expect(fake.calls('close_repo')).toEqual([{ path: '/src/beta' }]);
  });

  it('stays where it was when a repository cannot be opened', async () => {
    await boot();
    await open('/src/alpha');
    await open('/src/gone');
    expect(activeTab()).toBe('alpha');
    expect($('#toast').textContent).toContain('folder not found');
  });

  it('shows the repository clicked last, however slowly the first one opens', async () => {
    await boot();
    const slow = deferred<{ path: string }>();
    fake.handlers.open_repo = ({ path }) => path === '/src/alpha' ? slow.promise : { path };
    await act(async () => { void app.openRepo('/src/alpha'); void app.openRepo('/src/beta'); });
    await act(async () => slow.resolve({ path: '/src/alpha' }));
    await settle();
    expect(activeTab()).toBe('beta');
  });

  it('looks for repositories again whenever the dialog opens, and opens a typed folder', async () => {
    await boot();
    await open('/src/alpha');
    fake.handlers.list_repos = () => [{ path: '/src/fresh', name: 'fresh' }];
    await press(document.body, 'o', { ctrlKey: true });
    await settle();
    expect(texts('.repo-item-name')).toContain('fresh');
    const search = $<HTMLInputElement>('#repo-dialog input');
    await type(search, '/src/fre');
    await press(search, 'ArrowDown');
    await press(search, 'Enter');
    await settle();
    expect(fake.calls('open_repo').at(-1)).toEqual({ path: '/src/fre' });
    await open('/src/fresh');
    expect($('#repo-dialog')).toBeNull();
  });

  it('restores the tabs of the last session without touching the recent list', async () => {
    fake.state.sessions.default = { tabs: [{ path: '/src/alpha', alias: 'Main' }, { path: '/src/gone', alias: null }, { path: '/src/beta', alias: null }], active: '/src/beta' };
    await boot();
    expect(tabs()).toEqual(['Main', 'beta']);
    expect(activeTab()).toBe('beta');
    expect(fake.calls('open_repo').every(args => args.remember === false)).toBe(true);
    expect($('#toast').textContent).toContain('1');
  });
});

describe('open tabs', () => {
  it('are saved again after a failure, which is told once', async () => {
    await boot();
    const save = fake.handlers.set_session;
    fake.handlers.set_session = () => { throw 'settings.toml is in use'; };
    vi.useFakeTimers();
    try {
      await act(() => app.openRepo('/src/alpha'));
      await act(() => vi.advanceTimersByTimeAsync(10_000));
      const tries = fake.calls('set_session').length;
      expect([tries > 2, tries < 8]).toEqual([true, true]);
      expect(app.notices.store.get().items).toMatchObject([{ kind: 'error', text: 'settings.toml is in use' }]);
      act(() => app.notices.clear());
      fake.handlers.set_session = save;
      await act(() => vi.advanceTimersByTimeAsync(30_000)); // nothing else changes
      expect(fake.state.sessions.default).toEqual({ tabs: [{ path: '/src/alpha', alias: null }], active: '/src/alpha' });
      expect([fake.calls('set_session').length, app.notices.store.get().items]).toEqual([tries + 1, []]);
      await act(() => vi.advanceTimersByTimeAsync(60_000));
      expect(fake.calls('set_session')).toHaveLength(tries + 1);
    } finally { vi.useRealTimers(); }
  });

  it('of one profile are never saved for another while switching', async () => {
    await boot();
    await open('/src/alpha');
    const save = fake.handlers.set_session, slow = deferred<unknown>();
    fake.handlers.set_session = () => { throw 'settings.toml is in use'; };
    fake.handlers.switch_profile = ({ id }) => slow.promise.then(() => fake.state.profiles = { ...fake.state.profiles, active: id });
    vi.useFakeTimers();
    try {
      const switching = app.switchProfile('work');
      await act(() => vi.advanceTimersByTimeAsync(10));
      const tries = fake.calls('set_session').length;
      fake.handlers.set_session = save;
      await act(() => vi.advanceTimersByTimeAsync(60_000));
      expect(fake.calls('set_session')).toHaveLength(tries);
      await act(async () => { slow.resolve(null); await switching; await vi.advanceTimersByTimeAsync(60_000); });
      expect(fake.calls('set_session').slice(tries).map(({ profile }) => profile)).not.toContain('default');
    } finally { vi.useRealTimers(); }
  });
});

describe('the tabs', () => {
  const saved = () => fake.calls('set_session').map(({ session }) => session.tabs.map((tab: { path: string }) => tab.path).join());

  it('are saved as soon as they change, and once per change', async () => {
    await boot();
    await open('/src/alpha');
    expect(saved()).toEqual(['/src/alpha']);
    expect(fake.state.sessions.default).toEqual({ tabs: [{ path: '/src/alpha', alias: null }], active: '/src/alpha' });
    await act(async () => app.workspace.setAlias('/src/alpha', 'Main'));
    expect(fake.state.sessions.default.tabs[0].alias).toBe('Main');
    await act(() => app.workspace.refresh('/src/alpha')); // nothing about the tabs
    expect(saved()).toHaveLength(2);
  });

  it('are saved one after the other, so that the last change wins', async () => {
    await boot();
    const slow = deferred<void>(), save = fake.handlers.set_session;
    fake.handlers.set_session = async args => { await slow.promise; return save(args); };
    await open('/src/alpha');
    await open('/src/beta');
    await open('/src/fresh');
    expect(saved()).toEqual(['/src/alpha']);
    await act(async () => slow.resolve());
    await settle();
    expect(saved()).toEqual(['/src/alpha', '/src/alpha,/src/beta,/src/fresh']);
    expect(fake.state.sessions.default.active).toBe('/src/fresh');
  });

  it('are sent again after a failed save, also when the change was undone', async () => {
    await boot();
    await open('/src/alpha');
    const save = fake.handlers.set_session;
    // The backend keeps them, and saves them at the end.
    fake.handlers.set_session = args => { save(args); throw 'disk full'; };
    await open('/src/beta');
    fake.handlers.set_session = save;
    await act(() => app.workspace.close('/src/beta'));
    await settle();
    expect(fake.state.sessions.default).toEqual({ tabs: [{ path: '/src/alpha', alias: null }], active: '/src/alpha' });
  });

  it('are not saved while those of the last time are still opening', async () => {
    fake.state.sessions.default = { tabs: [{ path: '/src/alpha', alias: null }, { path: '/src/beta', alias: null }], active: '/src/beta' };
    const slow = deferred<void>(), answer = fake.handlers.open_repo;
    fake.handlers.open_repo = async args => { if (args.path === '/src/beta') await slow.promise; return answer(args); };
    let booting!: Promise<void>;
    await boot(() => act(async () => { booting = app.start(); }));
    await act(() => app.openRepo('/src/fresh'));
    await settle();
    expect(saved()).toEqual([]);
    await act(async () => { slow.resolve(); await booting; });
    await settle();
    expect(fake.state.sessions.default.tabs.map((tab: { path: string }) => tab.path).sort()).toEqual(['/src/alpha', '/src/beta', '/src/fresh']);
  });

  it('are saved again after it failed, which is told once', async () => {
    await boot();
    const save = fake.handlers.set_session;
    fake.handlers.set_session = () => { throw 'disk full'; };
    vi.useFakeTimers();
    try {
      await act(async () => { void app.openRepo('/src/alpha'); await vi.advanceTimersByTimeAsync(0); });
      const told = () => app.notices.store.get().items.filter(notice => notice.kind === 'error');
      expect(told()).toMatchObject([{ text: 'disk full' }]);
      act(() => app.notices.clear());
      await act(() => vi.advanceTimersByTimeAsync(20_000));
      expect(saved().length).toBeGreaterThan(2);
      expect(told()).toEqual([]);
      fake.handlers.set_session = save;
      await act(() => vi.advanceTimersByTimeAsync(20_000));
      expect(fake.state.sessions.default.active).toBe('/src/alpha');
      const { length } = saved();
      await act(() => vi.advanceTimersByTimeAsync(20_000));
      expect(saved()).toHaveLength(length);
      // The next time it fails is news again.
      fake.handlers.set_session = () => { throw 'disk full'; };
      await act(async () => { app.workspace.setAlias('/src/alpha', 'Main'); await vi.advanceTimersByTimeAsync(0); });
      expect(told()).toMatchObject([{ text: 'disk full' }]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('profiles', () => {
  it('swaps repositories, and keeps the tabs of each profile', async () => {
    await boot();
    await open('/src/alpha');
    await act(() => app.switchProfile('work'));
    await settle();
    expect(fake.state.sessions.default).toEqual({ tabs: [{ path: '/src/alpha', alias: null }], active: '/src/alpha' });
    expect(tabs()).toEqual([]);
    expect($('.profile-name').textContent).toBe('Work');
    expect(texts('.repo-item-name')).toContain('api');
    expect(texts('.repo-item-name')).not.toContain('beta');
    await act(() => app.switchProfile('default'));
    await settle();
    expect(tabs()).toEqual(['alpha']);
  });

  it('drops answers that belong to the previous profile', async () => {
    await boot();
    const slow = deferred<unknown>();
    fake.handlers.list_repos = () => slow.promise;
    await act(async () => { void app.findRepos(); });
    fake.handlers.list_repos = () => [];
    await act(() => app.switchProfile('work'));
    await act(async () => slow.resolve([{ path: '/home/secret', name: 'secret' }]));
    await settle();
    expect(texts('.repo-item-name')).not.toContain('secret');
  });

  it('leaves a repository that opens too late to the previous profile', async () => {
    await boot();
    const answers: Record<string, ReturnType<typeof deferred<unknown>>> = { '/src/alpha': deferred(), '/src/gone': deferred() };
    const answer = fake.handlers.open_repo;
    fake.handlers.open_repo = args => answers[args.path]?.promise ?? answer(args);
    let opening!: Promise<boolean[]>;
    await act(async () => { opening = Promise.all([app.openRepo('/src/alpha'), app.openRepo('/src/gone')]); });
    await act(() => app.switchProfile('work'));
    await open('/office/api');
    await act(async () => {
      answers['/src/alpha'].resolve({ path: '/src/alpha', report: null });
      answers['/src/gone'].reject('folder not found: /src/gone');
      expect(await opening).toEqual([false, false]);
    });
    await settle();
    expect([tabs(), activeTab()]).toEqual([['api'], 'api']);
    expect(app.notices.store.get().items).toEqual([]); // nor its error
    await act(() => app.switchProfile('default'));
    expect(fake.state.sessions.work.tabs.map((tab: { path: string }) => tab.path)).toEqual(['/office/api']);
  });

  it('keeps the tabs of the profile it leaves, however long saving them takes', async () => {
    await boot();
    await open('/src/alpha');
    const slow = deferred<void>(), save = fake.handlers.set_session;
    fake.handlers.set_session = async args => { await slow.promise; return save(args); };
    await open('/src/beta');
    await act(async () => app.workspace.setAlias('/src/alpha', 'Main')); // while beta is being saved
    let switching!: Promise<void>;
    await act(async () => { switching = app.switchProfile('work'); });
    await settle();
    expect(fake.calls('switch_profile')).toEqual([]);
    await act(async () => { slow.resolve(); await switching; });
    await settle();
    expect(fake.state.sessions.default.tabs).toEqual([{ path: '/src/alpha', alias: 'Main' }, { path: '/src/beta', alias: null }]);
    expect(fake.calls('set_session').every(({ profile }) => profile === 'default')).toBe(true); // nothing to save in the new one yet
  });

  it('tells about tabs that cannot be saved in each of them', async () => {
    await boot();
    fake.handlers.set_session = () => { throw 'disk full'; };
    const told = () => app.notices.store.get().items.length;
    await open('/src/alpha');
    expect(told()).toBe(1);
    await act(() => app.switchProfile('work'));
    expect(told()).toBe(0);
    await open('/office/api');
    expect(told()).toBe(1);
  });

  it('creates a profile and moves into it', async () => {
    await boot();
    await click($('#profile-switcher'));
    await pick('New profile…');
    await type($<HTMLInputElement>('.gg-modal-card input'), 'Client');
    await click($('.gg-modal-card [type="submit"], .gg-modal-card .btn-primary'));
    await settle();
    expect(fake.calls('create_profile')[0].draft).toMatchObject({ name: 'Client' });
    expect(fake.calls('switch_profile')).toEqual([{ id: 'new' }]);
  });
});

describe('left panel', () => {
  beforeEach(async () => { await boot(); await open('/src/alpha'); });

  it('shows folders, hides a branch from the graph and filters every section', async () => {
    expect(row('search')).toBeTruthy();
    await click(row('feat'));
    expect(row('search')).toBeUndefined();
    await click(row('feat'));
    await click(labelled('Hide in graph', row('search')));
    await settle();
    expect(fake.calls('repo_graph').at(-1)!.exclude).toEqual(['feat/search']);
    await type($<HTMLInputElement>('#sidebar-filter'), 'bug');
    expect(texts('.side-title')).toEqual(['Remotes']);
    await press($('#sidebar-filter'), 'Escape');
    expect(texts('.side-title').length).toBeGreaterThan(3);
  });

  it('selects on click, says when a commit is not loaded, and checks out on double click', async () => {
    await click(row('search'));
    await settle();
    expect($('.oid').textContent).toBe(oid(2).slice(0, 7));
    await click(row('tree'));
    expect($('#toast')).toBeTruthy();
    await dblclick(row('search'));
    await settle();
    expect(fake.calls('checkout_branch')).toEqual([{ path: '/src/alpha', target: 'feat/search' }]);
  });

  it('offers only the actions that fit the branch', async () => {
    const items = () => texts('[role="menuitem"]');
    await menu(row('main'));
    expect(items()).not.toContain('Check out main');
    expect(items().some(label => label.startsWith('Pull'))).toBe(true);
    await press($('[role="menu"]'), 'Escape');
    await menu(row('search'));
    expect(items()).toContain('Check out feat/search');
    expect(items().some(label => label.startsWith('Pull'))).toBe(false);
    await press($('[role="menu"]'), 'Escape');
  });

  it('asks before deleting, and deletes on the remote too', async () => {
    await click(row('fix'));
    await click(row('fix'));
    await menu(row('bug'));
    await pick('Delete from the remote…');
    expect(fake.calls('delete_remote_branch')).toEqual([]);
    await click($('.gg-modal-card .btn-danger'));
    await settle();
    expect(fake.calls('delete_remote_branch')).toEqual([{ path: '/src/alpha', remote: 'origin', name: 'fix/bug' }]);
  });
});

describe('a branch that is here and on the remote', () => {
  const remoteCall = { path: '/src/alpha', remote: 'origin', name: 'feat/search' };
  const options = () => [...document.querySelectorAll<HTMLButtonElement>('.gg-menu-flyout [role="menuitem"]')].map(item => [item.textContent, item.disabled]);
  const choose = async (target: Element, label: string) => { await menu(target); await pick('Delete'); await pick(label); };
  const confirm = async () => { await click($('.gg-modal-card .btn-danger')); await settle(); };
  beforeEach(async () => {
    const remotes = fake.parts.remoteBranches({}) as object[];
    fake.parts.remoteBranches = () => [...remotes, { name: 'feat/search', remote: 'origin', oid: oid(2), subject: 's' }];
    const branches = fake.parts.branches({}) as { name: string }[];
    fake.parts.branches = () => branches.map(branch => branch.name === 'feat/tree' ? { ...branch, upstream: 'origin/main' } : branch);
    await boot();
    await open('/src/alpha');
  });

  it('can go from here only, or from the remote only', async () => {
    await choose(row('search'), 'Local branch only…');
    await confirm();
    expect(fake.calls('delete_branch')).toEqual([{ path: '/src/alpha', name: 'feat/search', force: false }]);
    expect(fake.calls('delete_remote_branch')).toEqual([]);
    await choose(row('search'), 'Branch on origin only…');
    await confirm();
    expect(fake.calls('delete_remote_branch')).toEqual([remoteCall]);
    expect(fake.calls('delete_branch')).toHaveLength(1);
  });

  it('goes from both after one question, which counts the lost commits', async () => {
    fake.handlers.commits_only_on = () => 2;
    await choose(row('search'), 'Both…');
    expect($('.gg-modal-card').textContent).toContain('2 commits are on no other branch or tag');
    expect(fake.calls('commits_only_on')).toEqual([{ path: '/src/alpha', local: 'feat/search', remote: 'origin/feat/search' }]);
    expect(fake.calls('delete_remote_branch')).toEqual([]);
    await confirm();
    expect(fake.calls('delete_remote_branch')).toEqual([remoteCall]);
    expect(fake.calls('delete_branch')).toEqual([{ path: '/src/alpha', name: 'feat/search', force: true }]);
  });

  it('stays here when the remote refuses', async () => {
    fake.handlers.delete_remote_branch = () => { throw 'protected branch'; };
    await choose(row('search'), 'Both…');
    await confirm();
    expect(fake.calls('delete_branch')).toEqual([]);
    expect($('#toast').textContent).toContain('protected branch');
  });

  it('keeps the checked-out branch, and never offers a differently named one it tracks', async () => {
    await menu(row('main'));
    await pick('Delete');
    expect(options()).toEqual([['Local branch only…', true], ['Branch on origin only…', false], ['Both…', true]]);
    await press($('.gg-menu-flyout'), 'Escape');
    await menu(row('tree'));
    expect(texts('[role="menuitem"]')).toContain('Delete…');
    await press($('[role="menu"]'), 'Escape');
  });
});

describe('changes', () => {
  beforeEach(async () => {
    fake.state.entries = [{ Untracked: { path: 'src/new.ts' } }];
    await boot();
    await open('/src/alpha');
  });

  it('stages and commits, keeping an unfinished message across tabs', async () => {
    expect(texts('.repo-tab-changes')).toEqual(['1']);
    await type($<HTMLInputElement>('#commit-summary'), 'Add new');
    await open('/src/beta');
    expect($<HTMLInputElement>('#commit-summary').value).toBe('');
    await open('/src/alpha');
    expect($<HTMLInputElement>('#commit-summary').value).toBe('Add new');
    await click(labelled('Stage', $('.change-row')));
    await settle();
    await click($('#btn-commit'));
    await settle();
    expect(fake.calls('stage_files')).toEqual([{ path: '/src/alpha', paths: ['src/new.ts'] }]);
    expect(fake.calls('commit')[0]).toMatchObject({ path: '/src/alpha', message: 'Add new', amend: false });
    expect($<HTMLInputElement>('#commit-summary').value).toBe('');
  });

  it('knows a renamed file by both of its names, wherever it is unstaged', async () => {
    const renamed = (xy: string) => ({ Renamed: { path: 'z.txt', orig_path: 'a.txt', xy } });
    fake.state.entries = [renamed('R.'), { Modified: { path: 'b.txt', xy: 'M.' } }];
    await act(() => app.workspace.refresh('/src/alpha'));
    const file = $('.change-row');
    await press(file, ' ');
    await click(labelled('Unstage', file));
    await click([...document.querySelectorAll('.stage-all-btn')].find(button => button.textContent === 'Unstage all')!);
    await menu(file);
    await pick('Unstage');
    fake.handlers.repo_diff_hunks = () => ({ binary: false, hunks: [] });
    await click(file);
    await settle();
    await click([...document.querySelectorAll('#changes-surface .surface-head button')].at(-1)!);
    await settle();
    const [one, all] = [['z.txt', 'a.txt'], ['z.txt', 'a.txt', 'b.txt']];
    expect(fake.calls('unstage_files').map(({ paths }) => paths)).toEqual([one, one, all, one, one]);

    // Renamed in the folder only. The other file of a copy stays as it is.
    fake.state.entries = [renamed('.R')];
    await act(() => app.workspace.refresh('/src/alpha'));
    await press($('.change-row'), ' ');
    await click(labelled('Discard changes…', $('.change-row')));
    await click($('.gg-modal-card .btn-danger'));
    await settle();
    fake.state.entries = [renamed('CR')];
    await act(() => app.workspace.refresh('/src/alpha'));
    await press($('.change-row[data-side="staged"]'), ' ');
    fake.state.entries = [renamed('RM')];
    await act(() => app.workspace.refresh('/src/alpha'));
    await press($('.change-row[data-side="unstaged"]'), ' ');
    await settle();
    expect(fake.calls('stage_files').map(({ paths }) => paths)).toEqual([one, ['z.txt']]);
    expect(fake.calls('discard_files')).toEqual([{ path: '/src/alpha', tracked: one, untracked: [] }]);
    expect(fake.calls('unstage_files').at(-1)!.paths).toEqual(['z.txt']);
  });

  it('never stages a file in conflict, nor everything for want of others', async () => {
    const fight = { path: 'fight.txt', kind: 'conflicted', label: 'UU', xy: 'UU' }, added = { path: 'src/new.ts', kind: 'untracked', label: '+', xy: '??' };
    await act(() => app.commands.stage('/src/alpha', [fight, added]));
    await act(() => app.commands.stage('/src/alpha', [fight]));
    await act(() => app.commands.unstage('/src/alpha', [fight]));
    expect(fake.calls('stage_files')).toEqual([{ path: '/src/alpha', paths: ['src/new.ts'] }]);
    expect(fake.calls('unstage_files')).toEqual([]);
  });

  it('discards only after a confirmation, telling files to restore from files to delete', async () => {
    const discard = () => click([...document.querySelectorAll('.change-row button')].find(button => button.getAttribute('aria-label')!.startsWith('Discard'))!);
    await discard();
    await press(document.activeElement!, 'Escape');
    await settle();
    expect(fake.calls('discard_files')).toEqual([]);
    await discard();
    await click($('.gg-modal-card .btn-danger'));
    await settle();
    expect(fake.calls('discard_files')).toEqual([{ path: '/src/alpha', tracked: [], untracked: ['src/new.ts'] }]);
  });

  it('shows how fresh the remotes are, and a click fetches when it could not', async () => {
    fake.handlers.fetch_in_background = () => { throw 'fatal: could not read Username'; };
    await boot();
    await open('/src/alpha');
    await act(async () => app.sync.tick());
    await settle();
    const freshness = $('#statusbar .status-button.warn');
    expect(freshness.textContent).toBe("Can't check for new commits");
    expect(freshness.title).toContain('could not read Username');
    await click(freshness);
    await settle();
    expect(fake.calls('fetch_remote')).toEqual([{ path: '/src/alpha', remote: null }]);
    expect($('#statusbar').textContent).toContain('Fetched just now');
  });

  it('refreshes the repository that changed on disk', async () => {
    fake.state.entries = [];
    await act(async () => fake.emit('gud://fs-changed', { path: '/src/alpha', only_files: false, ago: 0 }));
    await settle();
    expect(texts('.empty-state-title')).toEqual(['Working tree clean']);
  });

  describe('reads no more than it has to', () => {
    const READS = ['repo_files', 'repo_overview', 'repo_graph', 'repo_lists', 'repo_submodules'];
    const ALL = READS.slice(1);
    let seen: number[];
    const counts = () => READS.map(name => fake.calls(name).length);
    /** What has been read since it was asked last. */
    const read = () => { const now = counts(), names = READS.flatMap((name, i) => Array<string>(now[i] - seen[i]).fill(name)); seen = now; return names; };
    const changed = async (only_files: boolean, ago = 0) => { await act(async () => fake.emit('gud://fs-changed', { path: '/src/alpha', only_files, ago })); await settle(); };
    beforeEach(async () => { await settle(); seen = counts(); });

    it('after files have changed, and after anything else has', async () => {
      await changed(true);
      expect(read()).toEqual(['repo_files']);
      await changed(false);
      expect(read()).toEqual(ALL);
    });

    it('when what changed was there already, as after a command of its own', async () => {
      await act(() => app.workspace.refresh('/src/alpha'));
      expect(read()).toEqual(ALL);
      await changed(false, 60_000);
      await changed(true, 60_000);
      expect(read()).toEqual([]);
      await changed(false);
      expect(read()).toEqual(ALL);
    });

    it('while a refresh runs that has seen it, but again for what came later', async () => {
      const status = deferred<void>(), answer = fake.handlers.repo_status;
      fake.handlers.repo_status = async args => { await status.promise; return answer(args); };
      let running!: Promise<void>;
      await act(async () => { running = app.workspace.refresh('/src/alpha'); });
      await changed(false, 60_000);
      await act(async () => { status.resolve(); await running; });
      expect(read()).toEqual(ALL);

      const second = deferred<void>();
      fake.handlers.repo_status = async args => { await second.promise; return answer(args); };
      await act(async () => { running = app.workspace.refresh('/src/alpha'); });
      await changed(false, 60_000);
      await changed(true);
      await act(async () => { second.resolve(); await running; });
      expect(read().sort()).toEqual([...ALL, ...ALL].sort()); // of all that was asked, the most and the latest
    });

    it('but again when something could not be read', async () => {
      const lists = fake.handlers.repo_lists;
      fake.handlers.repo_lists = args => ({ ...lists(args) as object, complete: false });
      await act(() => app.workspace.refresh('/src/alpha'));
      read();
      await changed(false, 60_000);
      expect(read()).toEqual(ALL);
      fake.handlers.repo_lists = lists;
      await act(() => app.workspace.refresh('/src/alpha'));
      fake.handlers.repo_files = () => { throw 'gone'; };
      await changed(true);
      expect($('#repo-view').textContent).toContain('gone');
      read();
      await changed(true, 60_000);
      expect(read()).toEqual(['repo_files']);
    });

    it('once when the window gets the focus, however often it is told', async () => {
      const now = vi.spyOn(performance, 'now').mockImplementation(() => clock);
      let clock = 1e9;
      const focus = async () => { await act(async () => { window.dispatchEvent(new Event('focus')); }); await settle(); };
      await focus();
      clock += 50;
      await focus();
      expect(read()).toEqual(ALL);
      clock += 5000;
      await focus();
      expect(read()).toEqual(ALL);
      // Somebody was elsewhere in between, however short.
      clock += 50;
      await act(async () => { window.dispatchEvent(new Event('blur')); });
      clock += 50;
      await focus();
      expect(read()).toEqual(ALL);
      now.mockRestore();
    });
  });
});

describe('commits and shortcuts', () => {
  beforeEach(async () => { await boot(); await open('/src/alpha'); });

  it('walks the graph with the arrow keys', async () => {
    const graph = $('#graph-container');
    await press(graph, 'ArrowDown');
    await settle();
    expect($('.detail-subject').textContent).toBe('Message of 2');
    await press(graph, 'ArrowUp');
    await settle();
    expect($('.detail-subject').textContent).toBe('Message of 1');
  });

  it('previews the files of a commit while walking them with the arrow keys', async () => {
    fake.parts.commitFiles = () => ['a.ts', 'b.ts', 'c.ts', 'd.ts'].map(path => ({ path, status: 'M' }));
    fake.handlers.commit_file_sides = () => { throw 'not needed'; };
    await click($(`[data-oid="${oid(2)}"]`));
    await settle();
    const focused = () => document.activeElement!, shown = () => document.querySelector('#diff-surface .surface-path')?.textContent ?? null;
    const files = [...document.querySelectorAll<HTMLElement>('.detail-file-row')];
    files[0].focus();
    await click(files[0]);
    await press(focused(), 'ArrowDown');
    expect([focused(), shown()]).toEqual([files[1], 'b.ts']);
    await press(focused(), 'ArrowDown', { repeat: true });
    await press(focused(), 'ArrowDown', { repeat: true });
    expect([focused(), shown()]).toEqual([files[3], 'b.ts']);
    await act(async () => { focused().dispatchEvent(new KeyboardEvent('keyup', { key: 'ArrowDown', bubbles: true })); });
    expect(shown()).toBe('d.ts');
    await press(focused(), 'ArrowDown');
    expect([focused(), shown()]).toEqual([files[3], 'd.ts']);
    await press(focused(), 'ArrowUp');
    expect(shown()).toBe('c.ts');
    await settle();
    expect(new Set(fake.calls('commit_file_sides').map(call => call.file))).toEqual(new Set(['a.ts', 'b.ts', 'd.ts', 'c.ts']));
  });

  it('moves to the nearest match while typing in find, then through the others', async () => {
    await press(document.body, 'f', { ctrlKey: true });
    const input = $<HTMLInputElement>('#graph-find input');
    await type(input, 'commit');
    await act(() => new Promise(resolve => setTimeout(resolve, 200)));
    expect($('#graph-find .hint').textContent).toBe('1/3');
    await press(input, 'Enter');
    await press(input, 'Enter');
    await settle();
    expect($('#graph-find .hint').textContent).toBe('3/3');
    expect($('.detail-subject').textContent).toBe('Message of 3');
    await press(input, 'Enter');
    expect($('#graph-find .hint').textContent).toBe('1/3');
  });

  it.each([
    ['Edit commit message…', 'Message of 1\n\nBody'],
    ['Recompose commit with AI (preview)', 'Better words'],
  ])('editing a commit message sends only the message: %s', async (item, proposed) => {
    fake.handlers.ai_recompose_commit_message = () => 'Better words';
    await menu($(`[data-oid="${oid(1)}"]`));
    await pick(item);
    const input = $<HTMLTextAreaElement>('[role="dialog"] textarea');
    expect(input.value).toBe(proposed);
    await type(input, 'New words');
    await click([...document.querySelectorAll('[role="dialog"] button')].find(button => button.textContent === 'Amend')!);
    await settle();
    expect(fake.calls('commit')).toEqual([{ path: '/src/alpha', message: 'New words', amend: true, messageOnly: true, expectedHead: oid(1) }]);
  });

  it('ignores a slow message of a commit that is no longer selected', async () => {
    const slow = deferred<string>();
    fake.handlers.commit_message = ({ oid: id }) => id === oid(1) ? slow.promise : 'Second';
    await click($(`[data-oid="${oid(1)}"]`));
    await click($(`[data-oid="${oid(2)}"]`));
    await act(async () => slow.resolve('First'));
    await settle();
    expect($('.detail-subject').textContent).toBe('Second');
  });

  it('does not switch repositories under a dialog', async () => {
    await act(async () => app.store.set({ reflogOpen: true }));
    await settle();
    expect($('.reflog-selector').textContent).toBe('HEAD@{0}');
    await press(document.body, '1', { altKey: true });
    await settle();
    expect(activeTab()).toBe('alpha');
    await press($('#reflog-overlay'), 'Escape');
    await press(document.body, '1', { altKey: true });
    await settle();
    expect(activeTab()).toBe('beta');
  });

  it('shows a stopped rebase with its conflicts, and continues only without them', async () => {
    fake.parts.stopped = () => ({ kind: 'rebase', oid: '1', theirs: { branch: 'main' }, message: '' });
    fake.state.conflicts = [{ xy: 'UU', path: 'x.ts', worktree: 'x', binary: false, has_markers: true, has_base: true, has_ours: true, has_theirs: true }];
    await act(() => app.workspace.refresh('/src/alpha'));
    expect($('.conflict-path').textContent).toBe('x.ts');
    expect($('.conflict-row .badge').textContent).toBe('Both changed');
    expect($('#conflicts-head .hint').textContent).toContain('rebasing onto');
    fake.parts.stopped = () => ({ kind: 'revert', oid: '1', theirs: { oid: '1' }, message: '' });
    await act(() => app.workspace.refresh('/src/alpha'));
    expect($('#conflicts-head .hint').textContent).toContain('before the commit you are reverting');
    fake.parts.stopped = () => ({ kind: 'rebase', oid: '1', theirs: { branch: 'main' }, message: '' });
    expect($<HTMLButtonElement>('#operation-banner .btn-primary').disabled).toBe(true);
    fake.state.conflicts = [];
    await act(() => app.workspace.refresh('/src/alpha'));
    expect($<HTMLButtonElement>('#operation-banner .btn-primary').disabled).toBe(false);
  });
});

describe('committing while the index changes', () => {
  type Running = { command: string; path: string; args: Record<string, any>; end: (failure?: string) => Promise<void> };
  /** Commands that have begun and end when a test says so, and what each commit took. */
  let running: Running[], commits: Array<{ files: string[]; message: string }>;
  const tree = (files: Record<string, string>) => {
    fake.state.entries = Object.entries(files).map(([path, xy]) => xy === '??' ? { Untracked: { path } } : { Modified: { path, xy } });
  };
  const files = (): Record<string, string> => Object.fromEntries(fake.state.entries.map(({ Untracked, Modified }) => Untracked ? [Untracked.path, '??'] : [Modified.path, Modified.xy]));
  const move = (paths: string[], xy: string) => tree({ ...files(), ...Object.fromEntries(paths.filter(path => files()[path]).map(path => [path, xy])) });
  const waits = (command: string, effect: (args: Record<string, any>) => void) => {
    fake.handlers[command] = args => new Promise<void>((resolve, reject) => {
      const entry: Running = { command, path: args.path, args, end: async failure => {
        running.splice(running.indexOf(entry), 1);
        await act(async () => {
          const missing = args.paths?.find((path: string) => !files()[path]);
          if (missing) failure ??= `fatal: pathspec '${missing}' did not match any files`;
          if (failure) reject(failure); else { effect(args); resolve(); }
        });
        await settle();
      } };
      running.push(entry);
    });
  };
  const start = async (given: Record<string, string>) => {
    tree(given);
    await boot();
    await open('/src/alpha');
  };
  const summary = () => $<HTMLInputElement>('#commit-summary');
  const fileRow = (path: string, side = 'unstaged') => $(`.change-row[data-side="${side}"][title="${path}"]`);
  const space = (path: string, side?: string) => press(fileRow(path, side), ' ');
  const commit = async (message: string) => { await type(summary(), message); await press(summary(), 'Enter', { ctrlKey: true }); };
  const entry = (path: string) => ({ path, kind: 'untracked', label: '+', xy: '??' });
  const names = () => running.map(({ command }) => command);
  const HELD = 'error: open("b.txt"): Permission denied\nfatal: adding files failed';

  beforeEach(() => {
    [running, commits] = [[], []];
    waits('stage_files', ({ paths }) => move(paths, 'A.'));
    waits('unstage_files', ({ paths }) => move(paths, '??'));
    waits('discard_files', ({ untracked }) => tree(Object.fromEntries(Object.entries(files()).filter(([path]) => !untracked.includes(path)))));
    waits('stage_hunk', () => {});
    fake.handlers.commit = ({ message }) => {
      const staged = Object.entries(files()).filter(([, xy]) => xy === 'A.');
      commits.push({ files: staged.map(([path]) => path), message });
      tree(Object.fromEntries(Object.entries(files()).filter(([, xy]) => xy !== 'A.')));
    };
  });

  it('takes only the file that is on its way, not everything', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??', 'd.txt': '??' });
    await space('b.txt');
    await commit('Add b');
    expect(commits).toEqual([]);
    while (running.length) await running[0].end();
    expect(commits).toEqual([{ files: ['b.txt'], message: 'Add b' }]);
    expect(files()).toEqual({ 'c.txt': '??', 'd.txt': '??' });
    expect([summary().value, $('#toast').textContent]).toEqual(['', 'Committed.']);
  });

  it('takes the file that is on its way as well as those staged before', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??', 'd.txt': 'A.' });
    await space('b.txt');
    await commit('Add b and d');
    while (running.length) await running[0].end();
    expect(commits).toEqual([{ files: ['b.txt', 'd.txt'], message: 'Add b and d' }]);
  });

  it('is not made twice, also when the box was left and shown again', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??', 'd.txt': '??' });
    await space('b.txt');
    await commit('Add b');
    const button = () => $<HTMLButtonElement>('#btn-commit');
    for (const [away, back] of [[`[data-oid="${oid(1)}"]`, '#rp-detail .pane-head .icon-btn'], ['.home-tab', '.repo-tab']]) {
      await click($(away));
      await settle();
      expect(button()).toBeNull();
      await click($(back));
      await settle();
      expect(button().disabled).toBe(true);
      await press(summary(), 'Enter', { ctrlKey: true });
    }
    await act(async () => { void app.commands.commit('/src/alpha', [entry('c.txt'), entry('d.txt')]); });
    while (running.length) await running[0].end();
    expect(commits).toEqual([{ files: ['b.txt'], message: 'Add b' }]);
    await type(summary(), 'The rest');
    expect([button().disabled, button().textContent]).toEqual([false, 'Stage all and commit (2)']);
  });

  it('amends with the file that is on its way', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??' });
    await click($('#commit-options input'));
    await settle();
    act(() => app.store.set(({ ui }) => ({ ui: ui && { ...ui, confirm: { ...ui.confirm, amend: false } } })));
    await space('b.txt');
    await commit('Better');
    while (running.length) await running[0].end();
    expect(commits).toEqual([{ files: ['b.txt'], message: 'Better\n\nBody' }]);
  });

  it.each([['nothing else', '??'], ['another file', 'A.']])('makes none when staging fails and %s is staged, and keeps the message', async (_, xy) => {
    await start({ 'b.txt': '??', 'd.txt': xy });
    await space('b.txt');
    await commit('Add b');
    await running[0].end(HELD);
    while (running.length) await running[0].end();
    expect(commits).toEqual([]);
    expect(files()).toEqual({ 'b.txt': '??', 'd.txt': xy });
    expect(summary().value).toBe('Add b');
    expect($('#toast.error').textContent).toBe('Nothing was committed, because the step before it failed: error: open("b.txt"): Permission denied');
    // Now that this was said, the next one is about what is there.
    await press(summary(), 'Enter', { ctrlKey: true });
    while (running.length) await running[0].end();
    expect(commits).toEqual([{ files: xy === 'A.' ? ['d.txt'] : ['b.txt', 'd.txt'], message: 'Add b' }]);
  });

  it('makes none when any of the files on their way fails, not only the last', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??', 'd.txt': 'A.' });
    await space('b.txt');
    await space('c.txt');
    await commit('Add all');
    await running[0].end(HELD);
    while (running.length) await running[0].end();
    expect(commits).toEqual([]);
    expect(files()).toEqual({ 'b.txt': '??', 'c.txt': 'A.', 'd.txt': 'A.' });
    expect([summary().value, $('#toast.error').textContent]).toEqual(['Add all', 'Nothing was committed, because the step before it failed: error: open("b.txt"): Permission denied']);
  });

  it('makes none when staging has failed, but nobody was told yet', async () => {
    await start({ 'b.txt': '??', 'd.txt': 'A.' });
    await space('b.txt');
    const status = deferred<void>(), answer = fake.handlers.repo_status;
    fake.handlers.repo_status = async args => { await status.promise; return answer(args); };
    await running[0].end(HELD);
    await commit('Add b and d');
    await act(async () => status.resolve());
    await settle();
    expect(commits).toEqual([]);
    expect(summary().value).toBe('Add b and d');
  });

  it('does not take other files when the only staged one goes', async () => {
    await start({ 'c.txt': '??', 'd.txt': 'A.' });
    await space('d.txt', 'staged');
    await commit('Add d');
    while (running.length) await running[0].end();
    expect(commits).toEqual([]);
    expect(files()).toEqual({ 'c.txt': '??', 'd.txt': '??' });
    expect([summary().value, $('#toast.error').textContent]).toEqual(['Add d', 'Nothing was committed: the staged files have just changed.']);
  });

  it('stages everything first when nothing is staged, but nothing that came later', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??', 'd.txt': '??' });
    await click(labelled('Discard changes…', fileRow('c.txt')));
    await click($('.gg-modal-card .btn-danger'));
    expect($('#btn-commit').textContent).toBe('Stage all and commit (3)');
    await commit('Add all');
    tree({ ...files(), 'e.txt': '??' });
    while (running.length) await running[0].end();
    expect(commits).toEqual([{ files: ['b.txt', 'd.txt'], message: 'Add all' }]);
    expect(files()).toEqual({ 'e.txt': '??' });
  });

  it('keeps the message when it fails, or staging everything first', async () => {
    await start({ 'b.txt': '??' });
    await commit('Add b');
    expect(names()).toEqual(['stage_files']);
    await running[0].end(HELD);
    expect(commits).toEqual([]);
    expect([summary().value, $('#toast.error').textContent]).toEqual(['Add b', 'error: open("b.txt"): Permission denied']);
    // And when a hook refuses.
    waits('commit', () => {});
    await press(summary(), 'Enter', { ctrlKey: true });
    await running[0].end();
    await running[0].end('no ticket number');
    expect([summary().value, $('#toast.error').textContent, $<HTMLButtonElement>('#btn-commit').disabled]).toEqual(['Add b', 'no ticket number', false]);
  });

  it('asks before it stages anything', async () => {
    await start({ 'b.txt': '??' });
    act(() => app.store.set(({ ui }) => ({ ui: ui && { ...ui, confirm: { ...ui.confirm, default_branch_commit: true } } })));
    await commit('Add b');
    expect($('.gg-modal-card')?.textContent).toContain('main');
    await press($('.gg-modal-card'), 'Escape');
    await settle();
    expect([names(), files(), summary().value]).toEqual([[], { 'b.txt': '??' }, 'Add b']);
  });

  it('keeps what is typed until the commit is made', async () => {
    await start({ 'd.txt': 'A.' });
    waits('commit', () => tree({}));
    await commit('Add d');
    await type($<HTMLTextAreaElement>('#commit-description'), 'For the next one');
    await running[0].end();
    expect([summary().value, $<HTMLTextAreaElement>('#commit-description').value]).toEqual(['', 'For the next one']);
  });

  it('runs one command after the other, and does not hold up other repositories', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??', 'd.txt': 'A.', 'e.txt': '??' });
    waits('commit', () => {});
    const { commands } = app;
    const hunk = { header: '@@ -1 +1 @@', lines: [] };
    await act(async () => {
      void commands.stage('/src/alpha', [entry('b.txt')]);
      void commands.unstage('/src/alpha', [entry('d.txt')]);
      void commands.applyHunk('/src/alpha', { path: 'c.txt', side: 'unstaged' }, 0, hunk);
    });
    await commit('Add b');
    await act(async () => { void commands.stage('/src/alpha', [entry('e.txt')]); void commands.stage('/src/beta', [entry('e.txt')]); });
    await settle();
    expect(running.map(({ command, path }) => [command, path])).toEqual([['stage_files', '/src/alpha'], ['stage_files', '/src/beta']]);
    await running[1].end();
    const order: string[][] = [];
    while (running.length) {
      order.push(names());
      await running[0].end();
    }
    expect(order).toEqual([['stage_files'], ['unstage_files'], ['stage_hunk'], ['commit'], ['stage_files']]);
  });

  describe('files in the folder', () => {
    const row = (path: string) => click(labelled('Discard changes…', fileRow(path)));
    const yes = () => click($('.gg-modal-card .btn-danger'));
    const asked = () => !!document.querySelector('.gg-modal-card');
    const says = () => $('#toast.error').textContent;
    const busy = (titles: string) => `Nothing was discarded, because this is not finished yet: ${titles}.`;

    it('are not discarded while a commit or a command before it is under way', async () => {
      await start({ 'a.txt': '??', 'd.txt': 'A.' });
      waits('commit', () => tree({ 'a.txt': '??' }));
      await commit('Add d');
      await row('a.txt');
      expect([asked(), says()]).toEqual([false, busy('Commit')]);
      await act(async () => { void app.commands.stage('/src/alpha', [entry('a.txt')]); });
      await row('a.txt');
      expect([asked(), says()]).toEqual([false, busy('Commit, Stage')]);
      // Other repositories have nothing to do with it.
      await act(async () => { void app.commands.discard('/src/beta', [entry('a.txt')]); });
      await yes();
      expect(running.map(({ command, path }) => [command, path])).toEqual([['commit', '/src/alpha'], ['discard_files', '/src/beta']]);
      while (running.length) await running[0].end();
      expect(fake.calls('discard_files').map(({ path }) => path)).toEqual(['/src/beta']);
    });

    it('are not discarded when something began before the answer', async () => {
      await start({ 'a.txt': '??', 'b.txt': '??' });
      await row('a.txt');
      await act(async () => { void app.commands.stage('/src/alpha', [entry('b.txt')]); });
      await yes();
      expect(says()).toBe(busy('Stage'));
      await running[0].end(HELD);
      expect([fake.calls('discard_files'), files()]).toEqual([[], { 'a.txt': '??', 'b.txt': '??' }]);
    });

    it('are not discarded before a failure is told', async () => {
      await start({ 'b.txt': '??' });
      await space('b.txt');
      const status = fake.handlers.repo_status;
      let answer = () => {};
      fake.handlers.repo_status = args => new Promise(resolve => { answer = () => resolve(status(args)); });
      await running[0].end(HELD);
      await row('b.txt');
      expect([asked(), says()]).toEqual([false, busy('Stage')]);
      fake.handlers.repo_status = status;
      await act(async () => answer());
      await settle();
      expect(says()).toBe('error: open("b.txt"): Permission denied');
      await row('b.txt');
      await yes();
      expect(names()).toEqual(['discard_files']);
    });

    it.each([['a new file was staged', '??', 'A.'], ['a deleted file was written again', '.D', '.M']])('are not discarded when %s before the answer', async (_, before, after) => {
      await start({ 'a.txt': before, 'b.txt': '??' });
      await act(async () => { void app.commands.discard('/src/alpha', splitChanges(app.workspace.repo('/src/alpha')!.status).all); });
      tree({ 'a.txt': after, 'b.txt': '??' });
      await yes();
      expect([names(), says()]).toEqual([[], 'Nothing was discarded: a.txt has changed meanwhile.']);
      expect(fileRow('a.txt', after === 'A.' ? 'staged' : 'unstaged')).toBeTruthy();
    });

    it('are not discarded when a renamed file has another old name by the time of the answer', async () => {
      await start({ 'a.txt': '??' });
      const renamed = (from: string) => { fake.state.entries = [{ Renamed: { path: 'new.txt', orig_path: from, xy: '.R' } }]; };
      renamed('old.txt');
      await act(() => app.workspace.refresh('/src/alpha'));
      await act(async () => { void app.commands.discard('/src/alpha', splitChanges(app.workspace.repo('/src/alpha')!.status).all); });
      renamed('other.txt');
      await yes();
      expect([names(), says()]).toEqual([[], 'Nothing was discarded: new.txt has changed meanwhile.']);
    });

    it('are not overwritten by the solution of a conflict either', async () => {
      await start({ 'b.txt': '??' });
      waits('repo_resolve_conflict', () => {});
      await space('b.txt');
      const resolve = async (strategy: string) => {
        let done: boolean | undefined;
        await act(async () => { void app.commands.resolveConflict('/src/alpha', { path: 'c.txt' } as never, strategy).then(value => { done = value; }); });
        return done;
      };
      for (const strategy of ['ours', 'theirs', 'manual', 'delete']) expect(await resolve(strategy)).toBe(false);
      expect(says()).toBe('The conflict was not resolved, because this is not finished yet: Stage.');
      await running[0].end();
      expect(running).toEqual([]);
      await resolve('ours');
      expect(names()).toEqual(['repo_resolve_conflict']);
    });
  });

  it('does not write the solution of a conflict into the next one of the same file', async () => {
    const conflict = (theirs: string) => ({ xy: 'UU', path: 'x.ts', worktree: theirs, binary: false, has_markers: true, has_base: true, has_ours: true, has_theirs: true, stages: { base: 'b', ours: 'o', theirs } });
    // As the backend does it.
    fake.handlers.repo_resolve_conflict = ({ stages }) => { if (JSON.stringify(stages) !== JSON.stringify((fake.state.conflicts[0] as { stages: object }).stages)) throw OTHER_CONFLICT; };
    const edit = async () => { await click([...document.querySelectorAll('.conflict-actions button')].find(node => node.textContent === 'Edit')!); };
    const save = async () => { await click($('#conflict-edit-save')); await settle(); };
    fake.state.conflicts = [conflict('first')];
    await act(() => app.workspace.refresh('/src/alpha'));
    await edit();
    await type($<HTMLTextAreaElement>('#conflict-edit-input'), 'solved');
    fake.state.conflicts = [conflict('second')];
    await act(() => app.workspace.refresh('/src/alpha'));
    await save();
    expect(fake.calls('repo_resolve_conflict')).toMatchObject([{ content: 'solved', stages: { theirs: 'first' } }]);
    expect($<HTMLTextAreaElement>('#conflict-edit-input').value).toBe('solved');
    expect($('.toast-msg').textContent).toContain('Nothing was written: this file is in another conflict now');
    await click($('#conflict-edit-cancel'));
    await edit();
    expect($<HTMLTextAreaElement>('#conflict-edit-input').value).toBe('second');
    await save();
    expect(document.querySelector('#conflict-edit-input')).toBeNull();
  });

  it('lets conflicts and the message of a commit wait for it too', async () => {
    await start({ 'b.txt': '??' });
    waits('repo_resolve_conflict', () => {});
    waits('commit', () => {});
    await space('b.txt');
    await act(async () => { void app.commands.resolveConflict('/src/alpha', { path: 'c.txt' } as never, 'accept'); });
    await menu($(`[data-oid="${oid(1)}"]`));
    await pick('Edit commit message…');
    await click($('.gg-modal-card .btn-primary'));
    const order: string[][] = [];
    while (running.length) {
      order.push(names());
      await running[0].end();
    }
    expect(order).toEqual([['stage_files'], ['repo_resolve_conflict'], ['commit']]);
  });

  it('is not made on another branch', async () => {
    const status = fake.handlers.repo_status;
    const checkOut = (head: object) => { fake.handlers.repo_status = args => ({ ...status(args) as object, ...head }); };
    const refused = 'Nothing was committed, because something else has been checked out meanwhile.';
    await start({ 'b.txt': '??', 'd.txt': '??' });
    // While it stages everything itself.
    await commit('Add all');
    checkOut({ branch: 'other' });
    await running[0].end();
    expect([commits, $('#toast.error').textContent, summary().value]).toEqual([[], refused, 'Add all']);
    // While it waits, between two commits without a branch.
    checkOut({ branch: null });
    act(() => app.store.set(({ ui }) => ({ ui: ui && { ...ui, confirm: { ...ui.confirm, detached_head_commit: false } } })));
    await act(() => app.workspace.refresh('/src/alpha'));
    await space('d.txt', 'staged');
    await press(summary(), 'Enter', { ctrlKey: true });
    checkOut({ branch: null, head_oid: oid(2) });
    await running[0].end();
    expect([commits, $('#toast.error').textContent]).toEqual([[], refused]);
    await press(summary(), 'Enter', { ctrlKey: true });
    expect(commits).toHaveLength(1);
  });

  describe('when the profile is switched', () => {
    const TOLD = 'Nothing was committed in alpha, because the profile was switched. The message is still there.';
    const again = async () => { await open('/src/alpha'); return app.workspace.repo('/src/alpha')!; };

    it('is dropped and says so at once, and holds up nobody afterwards', async () => {
      await start({ 'b.txt': '??', 'c.txt': '??' });
      await space('b.txt');
      await commit('Add b');
      await act(() => app.switchProfile('work'));
      expect($('#toast.error').textContent).toBe(TOLD);
      expect(app.drafts.get('/src/alpha').draft.summary).toBe('Add b');
      // What git still does is shown there too, and is waited for.
      expect((await again()).busy).toEqual(['Stage']);
      await space('c.txt');
      expect(running.map(({ args }) => args.paths)).toEqual([['b.txt']]);
      while (running.length) await running[0].end();
      expect(commits).toEqual([]);
      expect([files(), app.workspace.repo('/src/alpha')!.busy]).toEqual([{ 'b.txt': 'A.', 'c.txt': 'A.' }, []]);
      await press(summary(), 'Enter', { ctrlKey: true });
      expect(commits).toEqual([{ files: ['b.txt', 'c.txt'], message: 'Add b' }]);
    });

    it('is not made after it has staged everything itself', async () => {
      await start({ 'b.txt': '??' });
      await commit('Add b');
      await act(() => app.switchProfile('work'));
      await running[0].end();
      expect([commits, $('#toast.error').textContent]).toEqual([[], TOLD]);
      expect((await again()).busy).toEqual([]);
      expect([summary().value, $<HTMLButtonElement>('#btn-commit').disabled]).toEqual(['Add b', false]);
    });

    it('is no turn that others wait for, however soon they come', async () => {
      await start({ 'b.txt': '??', 'c.txt': '??' });
      await space('b.txt');
      await commit('Add b');
      await act(() => app.workspace.leaveProfile(async () => {}).then(() => { void app.commands.stage('/src/alpha', [entry('c.txt')]); }));
      while (running.length) await running[0].end();
      expect([files(), commits]).toEqual([{ 'b.txt': 'A.', 'c.txt': 'A.' }, []]);
      expect(app.workspace.repo('/src/alpha')!.busy).toEqual([]);
    });

    it('is not described by the AI of the other one', async () => {
      const settings = fake.handlers.get_settings({}) as object;
      fake.handlers.get_settings = () => ({ ...settings, ai: { active: 'openai' } });
      fake.handlers.ai_generate_commit_message = () => 'Add b';
      await start({ 'b.txt': '??' });
      await space('b.txt');
      await click($('#commit-head button:last-child'));
      await act(() => app.switchProfile('work'));
      await running[0].end();
      expect(fake.calls('ai_generate_commit_message')).toEqual([]);
      expect(app.drafts.get('/src/alpha').writing).toBeNull();
    });

    it('waits to see whether that works, and is made when it does not', async () => {
      await start({ 'b.txt': '??' });
      const answer = deferred<void>();
      fake.handlers.switch_profile = () => answer.promise;
      await space('b.txt');
      await commit('Add b');
      let switching!: Promise<void>;
      await act(async () => { switching = app.switchProfile('work'); });
      await settle();
      expect(fake.calls('switch_profile')).toHaveLength(1);
      await running[0].end();
      expect(commits).toEqual([]);
      await act(async () => { answer.reject('profiles.toml is in use'); await switching; });
      await settle();
      expect(commits).toEqual([{ files: ['b.txt'], message: 'Add b' }]);
    });
  });

  it('is what the status bar names while others wait for it, also in a tab opened again', async () => {
    await start({ 'c.txt': '??', 'd.txt': 'A.' });
    waits('commit', () => tree({ 'c.txt': '??' }));
    const says = () => $('#statusbar .status-busy')?.textContent;
    await commit('Add d');
    expect(says()).toBe('Commit…');
    await act(() => app.workspace.close('/src/alpha'));
    await open('/src/alpha');
    expect([says(), $<HTMLButtonElement>('#btn-commit').disabled]).toEqual(['Commit…', true]);
    await space('c.txt');
    await space('d.txt', 'staged');
    await space('c.txt');
    expect(says()).toBe('Commit…Waiting: Stage, Unstage');
    await running[0].end();
    expect(says()).toBe('Stage…Waiting: Unstage, Stage');
    while (running.length) await running[0].end();
    expect(says()).toBeUndefined();
  });

  it('does not name what is over, nor what nobody waits for, while others are at work', async () => {
    await start({ 'b.txt': '??', 'c.txt': '??', 'd.txt': 'A.' });
    waits('fetch_remote', () => {});
    const says = () => $('#statusbar .status-busy').textContent;
    await act(async () => { void app.commands.fetch('/src/alpha'); });
    expect(says()).toBe('Fetch…');
    await space('b.txt');
    await space('d.txt', 'staged');
    expect(says()).toBe('Stage…Waiting: Unstage');
    fake.handlers.repo_status = () => new Promise(() => {}); // what was staged is not shown yet
    await running[1].end();
    expect([names(), says()]).toEqual([['fetch_remote', 'unstage_files'], 'Unstage…']);
    await click(labelled('Discard changes…', fileRow('c.txt')));
    expect($('#toast.error').textContent).toBe('Nothing was discarded, because this is not finished yet: Unstage.');
  });

  it('holds up no other repository, and stages both names of a file renamed in the folder', async () => {
    await start({ 'b.txt': '??' });
    fake.state.entries = [{ Renamed: { path: 'new.txt', orig_path: 'old.txt', xy: '.R' } }];
    await act(() => app.workspace.refresh('/src/alpha'));
    fake.handlers.stage_files = () => { tree({ 'new.txt': 'A.' }); };
    waits('commit', () => tree({}));
    await commit('Rename it');
    expect(fake.calls('stage_files')).toEqual([{ path: '/src/alpha', paths: ['new.txt', 'old.txt'] }]);
    expect(names()).toEqual(['commit']);
    await act(async () => { void app.commands.stage('/src/beta', [entry('b.txt')]); });
    expect(fake.calls('stage_files').at(-1)).toEqual({ path: '/src/beta', paths: ['b.txt'] });
    await running[0].end();
    expect($('#toast').textContent).toBe('Committed.');
  });

  it('is made on the same branch, also when that has a new commit', async () => {
    await start({ 'b.txt': '??' });
    await space('b.txt');
    await commit('Add b');
    const status = fake.handlers.repo_status;
    fake.handlers.repo_status = args => ({ ...status(args) as object, head_oid: oid(2) });
    await running[0].end();
    expect(commits).toEqual([{ files: ['b.txt'], message: 'Add b' }]);
  });

  it('has the AI describe the files it would take', async () => {
    const settings = fake.handlers.get_settings({}) as object;
    fake.handlers.get_settings = () => ({ ...settings, ai: { active: 'openai' } });
    fake.handlers.ai_generate_commit_message = () => 'Add b';
    const write = () => click($('#commit-head button:last-child'));
    await start({ 'b.txt': '??', 'c.txt': '??' });
    await space('b.txt');
    await write();
    await running[0].end();
    expect(fake.calls('ai_generate_commit_message')).toEqual([{ profile: 'default', path: '/src/alpha', scope: 'staged', draft: '' }]);
    expect(summary().value).toBe('Add b');
    // Stopped before it was asked.
    await space('c.txt');
    await write();
    await write();
    await running[0].end();
    expect(fake.calls('ai_generate_commit_message')).toHaveLength(1);
  });
});

describe('commit messages by AI', () => {
  const write = () => $<HTMLButtonElement>('#commit-head button:last-child');
  const summary = () => $<HTMLInputElement>('#commit-summary');
  const start = async () => {
    fake.state.entries = [{ Untracked: { path: 'src/new.ts' } }];
    const settings = fake.handlers.get_settings({}) as object;
    fake.handlers.get_settings = () => ({ ...settings, ai: { active: 'openai' } });
    await boot();
    await open('/src/alpha');
  };

  it('arrives in its own repository, keeps the typed notes for undo, and is cleared by the commit', async () => {
    await start();
    const answer = deferred<string>();
    fake.handlers.ai_generate_commit_message = () => answer.promise;
    await type(summary(), 'new file, #12');
    await click(write());
    expect(fake.calls('ai_generate_commit_message')).toEqual([{ profile: 'default', path: '/src/alpha', scope: 'all', draft: 'new file, #12' }]);
    await open('/src/beta');
    await act(async () => answer.resolve('Add new.ts (#12)\n\nIt was missing.'));
    await settle();
    expect(summary().value).toBe('');
    await open('/src/alpha');
    expect([summary().value, $<HTMLTextAreaElement>('#commit-description').value]).toEqual(['Add new.ts (#12)', 'It was missing.']);
    expect(fake.calls('commit')).toEqual([]);
    await click($('#commit-head button'));
    expect([summary().value, $<HTMLTextAreaElement>('#commit-description').value]).toEqual(['new file, #12', '']);
    await click($('#btn-commit'));
    await settle();
    expect(fake.calls('commit')).toEqual([{ path: '/src/alpha', message: 'new file, #12', amend: false, signOff: false }]);
    expect(summary().value).toBe('');
  });

  it('ignores the answer after stopping, and keeps the text when the AI fails', async () => {
    await start();
    const answer = deferred<string>();
    fake.handlers.ai_generate_commit_message = () => answer.promise;
    await type(summary(), 'Mine');
    await click(write());
    await click(write());
    await act(async () => answer.resolve('Too late'));
    await settle();
    expect(summary().value).toBe('Mine');
    fake.handlers.ai_generate_commit_message = () => { throw 'model not found'; };
    await click(write());
    await settle();
    expect(summary().value).toBe('Mine');
    expect(document.body.textContent).toContain('model not found');
  });

  it('starts with choosing a provider', async () => {
    await boot();
    await open('/src/alpha');
    fake.handlers.ai_get_config = () => ({ providers: [], active: 'local', commit_message_model: null, explain_model: null, user_instructions: '' });
    await click(write());
    await settle();
    expect(app.store.get()).toMatchObject({ settingsTab: 'ai', ai: 'local' });
  });
});

describe('moving a tab', () => {
  /** Each tab is 100 pixels wide, and 350 of the strip are seen, from 200 on. */
  const LEFT = 200, WIDTH = 350, TAB = 100;
  const names = ['a', 'b', 'c', 'd', 'e'];
  const strip = () => $('#repo-tabs');
  const tab = (name: string) => [...document.querySelectorAll<HTMLElement>('.repo-tab')].find(node => node.querySelector('.repo-tab-name')!.textContent === name)!;
  const pointer = (type: string, x: number, y = 20, init: PointerEventInit = {}) => {
    return act(async () => { strip().dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, clientX: x, clientY: y, buttons: type === 'pointerup' ? 0 : 1, ...init })); });
  };
  const middle = (name: string) => LEFT + TAB * (names.indexOf(name) + .5) - strip().scrollLeft;
  /** Presses a tab and takes it somewhere. */
  const take = async (name: string, x: number, y = 20) => {
    await act(async () => { tab(name).dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, pointerId: 1, button: 0, buttons: 1, clientX: middle(name), clientY: 20 })); });
    await pointer('pointermove', x, y);
  };
  /** What a browser makes of letting go where the button went down. */
  const letGo = (x: number, y = 20, over: Element = strip()) => act(async () => {
    // Without a pause: a timer that runs in between would come after the click.
    strip().dispatchEvent(new PointerEvent('pointerup', { bubbles: true, cancelable: true, pointerId: 1, clientX: x, clientY: y, buttons: 0 }));
    over.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
  });
  /** The line that shows where the tab lands, as the tab behind it, or the last one. */
  const line = () => {
    if (!$('.tab-line')) return null;
    const at = parseFloat($('.tab-line').style.left) + 1, seen = [...document.querySelectorAll('.repo-tab')];
    if (at === LEFT + WIDTH - 1 || at === LEFT + 1) return at === LEFT + 1 ? 'left edge' : 'right edge';
    const next = seen.find(node => node.getBoundingClientRect().left === at);
    return next ? '|' + next.querySelector('.repo-tab-name')!.textContent : at === seen.at(-1)!.getBoundingClientRect().right ? 'end' : 'nowhere';
  };
  const ghost = () => $('.tab-ghost')?.textContent ?? null;
  const saved = () => fake.state.sessions.default.tabs.map((saved: { path: string }) => saved.path.at(-1));

  beforeEach(async () => {
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
      const at = [...document.querySelectorAll('.repo-tab')].indexOf(this);
      if (at >= 0) return new DOMRect(LEFT + TAB * at - strip().scrollLeft, 0, TAB, 39);
      return this.id === 'repo-tabs' ? new DOMRect(LEFT, 0, WIDTH, 39) : new DOMRect();
    });
    Object.assign(Element.prototype, { setPointerCapture: () => {}, releasePointerCapture: () => {}, hasPointerCapture: () => true });
    await boot();
    for (const name of names) await open('/src/' + name);
    await open('/src/b');
    vi.mocked(fake.backend.invoke).mockClear();
  });
  afterEach(() => { vi.restoreAllMocks(); });

  it('shows where it lands and drops it there, without opening or reading anything', async () => {
    await take('b', middle('b') + 3);
    expect([ghost(), line()]).toEqual([null, null]); // still a click
    await letGo(middle('b') + 3, 20, tab('b'));
    vi.mocked(fake.backend.invoke).mockClear();

    await take('a', middle('c') - 5);
    expect([ghost(), line()]).toEqual(['a', '|c']);
    expect(tab('a').classList.contains('dragged')).toBe(true);
    await pointer('pointermove', middle('c') + 5);
    expect(line()).toBe('|d');
    await pointer('pointermove', middle('b') - 5); // back where it was
    expect([ghost(), line()]).toEqual(['a', null]);
    await pointer('pointermove', middle('c') + 5);
    await letGo(middle('c') + 5);
    expect([tabs(), ghost(), line(), activeTab()]).toEqual([['b', 'c', 'a', 'd', 'e'], null, null, 'b']);
    expect(document.querySelector('.repo-tab.dragged')).toBeNull();
    await settle();
    expect(saved()).toEqual(['b', 'c', 'a', 'd', 'e']);
    expect(vi.mocked(fake.backend.invoke).mock.calls.map(([command]) => command)).toEqual(['set_session']);
    await click(tab('a'));
    expect(activeTab()).toBe('a');
  });

  it('takes the space beside the tabs for their ends', async () => {
    await act(() => app.workspace.close('/src/d'));
    await act(() => app.workspace.close('/src/e'));
    await take('a', 900);
    expect(line()).toBe('end');
    await letGo(900);
    expect(tabs()).toEqual(['b', 'c', 'a']);
    await take('a', 5);
    expect(line()).toBe('left edge');
    await letGo(5);
    expect(tabs()).toEqual(['a', 'b', 'c']);
  });

  it.each<[string, () => unknown]>([
    ['Escape', () => press(document.body, 'Escape')],
    ['a lost capture', () => act(async () => { strip().dispatchEvent(new Event('lostpointercapture')); })],
    ['a pointer that is taken away', () => pointer('pointercancel', 0)],
    ['a button let go where the page did not see it', () => pointer('pointermove', 420, 20, { buttons: 0 })],
    ['another window', () => act(async () => { window.dispatchEvent(new Event('blur')); })],
    ['closing the tab', () => act(() => app.workspace.close('/src/a'))],
    ['closing another tab', () => act(() => app.workspace.close('/src/e'))],
    ['another profile', () => act(() => app.switchProfile('work'))],
  ])('ends with %s, and nothing moves', async (_, end) => {
    await take('a', middle('c') + 5);
    expect(line()).toBe('|d');
    await end();
    await settle();
    const now = tabs();
    expect([ghost(), line()]).toEqual([null, null]);
    await pointer('pointermove', middle('c') + 20);
    expect([ghost(), line()]).toEqual([null, null]);
    const active = activeTab();
    await letGo(middle('c') + 20, 20, document.querySelector('.repo-tab') ?? strip());
    expect([tabs(), activeTab()]).toEqual([now, active]);
    expect(now).toEqual(names.filter(name => now.includes(name)));
  });

  it('shows a place that is out of sight at the edge', async () => {
    await take('a', middle('d')); // of which the first half is seen
    expect(line()).toBe('right edge');
    await letGo(middle('d'));
    expect(tabs()).toEqual(['b', 'c', 'd', 'a', 'e']);
  });

  it('shows no line outside of the bar, and nothing moves there', async () => {
    await take('a', middle('c') + 5);
    await pointer('pointermove', middle('c') + 5, 80);
    expect([ghost(), line()]).toEqual(['a', null]);
    await letGo(middle('c') + 5, 80);
    expect([tabs(), ghost()]).toEqual([names, null]);
  });

  it('begins only with the left button on the tab itself', async () => {
    for (const [from, init] of [[tab('a'), { button: 1, buttons: 4 }], [tab('a'), { button: 2, buttons: 2 }], [tab('a').querySelector('.repo-tab-close')!, { button: 0, buttons: 1 }]] as const) {
      await act(async () => { from.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, pointerId: 1, clientX: 250, clientY: 20, ...init })); });
      await pointer('pointermove', 400, 20, init);
      expect(ghost()).toBeNull();
      await pointer('pointerup', 400);
    }
    await click(tab('a').querySelector('.repo-tab-close')!);
    await act(async () => { tab('c').dispatchEvent(new MouseEvent('auxclick', { bubbles: true, button: 1 })); });
    expect(tabs()).toEqual(['b', 'd', 'e']);
  });

  it('scrolls while the mouse is at an edge', async () => {
    let now = 0;
    const frames: FrameRequestCallback[] = [];
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation(frame => frames.push(frame));
    const run = (count: number) => act(async () => { for (let at = 0; at < count; at++) for (const frame of frames.splice(0)) frame(now += 16); });
    // jsdom knows no sizes, so nothing else keeps it in bounds.
    let left = 0;
    Object.defineProperty(strip(), 'scrollLeft', { configurable: true, get: () => left, set: value => { left = Math.max(0, Math.min(150, value)); } });
    await take('a', 350);
    await run(20);
    expect(left).toBe(0);
    await pointer('pointermove', LEFT + WIDTH - 1);
    await run(3);
    expect(left).toBeGreaterThan(20);
    await run(40);
    expect([left, line()]).toEqual([150, 'right edge']);
    await pointer('pointermove', LEFT + 1);
    await run(40);
    expect([left, line()]).toEqual([0, null]); // it is there already
    await pointer('pointermove', LEFT + WIDTH - 1);
    await run(40);
    await letGo(LEFT + WIDTH - 1);
    expect(tabs()).toEqual(['b', 'c', 'd', 'e', 'a']);
    const count = left;
    await run(5);
    expect(left).toBe(count);
  });

  it('goes by the keyboard too, but not in a terminal', async () => {
    const move = (key: string, target: Element = document.body) => press(target, key, { ctrlKey: true, shiftKey: true });
    const scrolled = vi.spyOn(Element.prototype, 'scrollIntoView');
    await move('PageDown');
    expect([tabs(), activeTab()]).toEqual([['a', 'c', 'b', 'd', 'e'], 'b']);
    expect(scrolled.mock.contexts.at(-1)).toBe(tab('b'));
    await move('PageUp');
    await move('PageUp');
    expect(tabs()).toEqual(['b', 'a', 'c', 'd', 'e']);
    await move('PageUp'); // it is the first
    expect(tabs()).toEqual(['b', 'a', 'c', 'd', 'e']);

    // The keyboard is on another one.
    tab('d').focus();
    await press(tab('d'), 'ArrowRight');
    await move('PageUp', tab('e'));
    expect([tabs(), activeTab(), document.activeElement]).toEqual([['b', 'a', 'c', 'e', 'd'], 'b', tab('e')]);
    tab('e').blur();

    vi.spyOn(TerminalSessions.prototype, 'attach').mockImplementation(() => {});
    act(() => app.store.set({ terminalOpen: true }));
    await move('PageDown', $('#terminal-panel').querySelector('*')!);
    expect(tabs()).toEqual(['b', 'a', 'c', 'e', 'd']);
    act(() => app.store.set({ terminalOpen: false, repoDialog: 'find' }));
    await move('PageDown');
    expect(tabs()).toEqual(['b', 'a', 'c', 'e', 'd']);
    act(() => app.store.set({ repoDialog: null, settingsTab: 'general' }));
    await move('PageDown'); // no tab is shown as the one in front
    expect(tabs()).toEqual(['b', 'a', 'c', 'e', 'd']);
  });

  it('goes on when the keyboard moves tabs meanwhile', async () => {
    await take('a', middle('c') + 5);
    await press(document.body, 'PageDown', { ctrlKey: true, shiftKey: true });
    await act(async () => { await new Promise(requestAnimationFrame); });
    expect([tabs(), ghost(), line()]).toEqual([['a', 'c', 'b', 'd', 'e'], 'a', '|d']);
    await letGo(middle('c') + 5);
    expect(tabs()).toEqual(['c', 'b', 'a', 'd', 'e']);
  });

  it('is in the menu of the tab', async () => {
    const item = (label: string) => [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find(item => item.textContent === label);
    await menu(tab('a'));
    expect([item('Move left')!.disabled, item('Move right')!.disabled]).toEqual([true, false]);
    await pick('Move right');
    expect([tabs(), activeTab()]).toEqual([['b', 'a', 'c', 'd', 'e'], 'b']);
    await act(() => app.workspace.closeOthers('/src/a'));
    await menu(tab('a'));
    expect([item('Move left'), item('Move right')]).toEqual([undefined, undefined]);
  });
});

describe('submodules', () => {
  const start = async (state = 'in-sync') => {
    fake.handlers.repo_submodules = ({ path }) => path === '/src/alpha' ? [{ path: 'vendor/lib', oid: oid(1), state, describe: null }] : [];
    await boot();
    await open('/src/alpha');
    await open('/src/beta');
    await open('/src/alpha');
    if (!row('vendor/lib')) await click([...document.querySelectorAll('.side-toggle')].find(button => button.textContent!.includes('Submodules'))!);
    await dblclick(row('vendor/lib'));
    await settle();
  };

  it('open next to their repository, and stay with it until it closes', async () => {
    await start();
    expect(fake.calls('open_repo').at(-1)).toEqual({ path: '/src/alpha/vendor/lib', remember: false });
    expect([tabs(), activeTab()]).toEqual([['alpha', 'lib', 'beta'], 'lib']);
    expect(document.querySelectorAll('.repo-tab.submodule')).toHaveLength(1);
    // Moving either one keeps them together.
    act(() => app.workspace.moveTab('/src/alpha/vendor/lib', 3));
    expect(tabs()).toEqual(['alpha', 'lib', 'beta']);
    act(() => app.workspace.moveTab('/src/alpha', 3));
    expect(tabs()).toEqual(['beta', 'alpha', 'lib']);
    await act(() => app.workspace.closeOthers('/src/alpha/vendor/lib'));
    expect(tabs()).toEqual(['alpha', 'lib']);
    await act(() => app.workspace.close('/src/alpha'));
    expect(tabs()).toEqual([]);
    expect(fake.calls('close_repo').map(call => call.path)).toEqual(['/src/beta', '/src/alpha', '/src/alpha/vendor/lib']);
  });

  it('close with the back button, which leads to their repository', async () => {
    await start();
    await open('/src/beta'); // the last tab used is not where it leads
    await open('/src/alpha/vendor/lib');
    await click($('#parent-repo'));
    await settle();
    expect([tabs(), activeTab()]).toEqual([['alpha', 'beta'], 'alpha']);
    expect(fake.calls('close_repo')).toEqual([{ path: '/src/alpha/vendor/lib' }]);
    expect($('#parent-repo')).toBeNull();
  });

  it('are downloaded first when missing, but only after asking', async () => {
    fake.handlers.repo_submodule_update = () => ({ code: 0, stdout: '', stderr: '' });
    await start('uninitialized');
    expect(tabs()).toEqual(['alpha', 'beta']);
    expect(fake.calls('repo_submodule_update')).toEqual([]);
    await click([...document.querySelectorAll('[role="dialog"] button')].find(button => button.textContent === 'Download')!);
    await settle();
    expect(fake.calls('repo_submodule_update')).toHaveLength(1);
    expect(activeTab()).toBe('lib');
  });
});

describe('failures', () => {
  it('shows submodules that are in sync', async () => {
    fake.handlers.repo_submodules = () => [
      { path: 'vendor/fine', oid: oid(1), state: 'in-sync', describe: null }, { path: 'vendor/moved', oid: oid(2), state: 'modified', describe: null },
    ];
    await boot();
    await open('/src/alpha');
    if (!row('vendor/fine')) await click([...document.querySelectorAll('#repo-view button')].find(button => button.textContent!.includes('Submodules'))!);
    expect([row('vendor/fine'), row('vendor/moved')].map(node => node.querySelector('.side-note')?.className)).toEqual([undefined, 'side-note modified']);
  });

  it('stay inside the panel that broke, and end with another repository or a retry', async () => {
    const log = vi.spyOn(console, 'error').mockImplementation(() => {});
    const worktrees = fake.parts.worktrees;
    // A worktree without a path is what a mismatch with the backend looks like.
    fake.parts.worktrees = ({ path }) => path === '/src/beta' ? [{ branch: null }] : [];
    await boot();
    await open('/src/alpha');
    await open('/src/beta');
    expect(document.querySelectorAll('.guard')).toHaveLength(1);
    expect([activeTab(), $('#center-pane') !== null, $('#commit-summary-row') !== null]).toEqual(['beta', true, true]);
    await click($('.repo-tab'));
    await settle();
    expect([activeTab(), $('.guard')]).toEqual(['alpha', null]);
    await open('/src/beta');
    expect($('.guard')).not.toBeNull();
    fake.parts.worktrees = worktrees;
    await act(() => app.workspace.refresh('/src/beta'));
    await click($('.guard button'));
    await settle();
    expect($('.guard')).toBeNull();
    log.mockRestore();
  });
});

describe('cloning', () => {
  it('fills in the folder, shows progress, can be cancelled, and opens the result', async () => {
    await boot();
    await act(async () => app.store.set({ repoDialog: 'clone' }));
    await settle();
    const [url, parent, folder] = document.querySelectorAll<HTMLInputElement>('#clone-panel input');
    await type(url, 'git@github.com:owner/tool.git');
    expect([parent.value, folder.value]).toEqual(['/src', 'tool']);
    let job = deferred<string>();
    fake.handlers.clone_repo = () => job.promise;
    const start = () => act(async () => { $('#clone-panel').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); });
    await start();
    const { id } = fake.calls('clone_repo')[0];
    await act(async () => fake.emit('gud://clone-progress', { id, line: 'Receiving objects: 45%', percent: 45 }));
    expect($<HTMLProgressElement>('.clone-progress progress').value).toBe(45);
    await click($('.clone-actions .btn-danger'));
    expect(fake.calls('cancel_clone')).toEqual([{ id }]);
    await act(async () => job.reject('clone cancelled'));
    await settle();

    job = deferred();
    await start();
    await act(async () => job.resolve('/src/tool'));
    await settle();
    expect(activeTab()).toBe('tool');
    expect($('#repo-dialog')).toBeNull();
  });

  it.each([
    ['opens the result in the profile that was loaded meanwhile', false, ['tool']],
    ['does not open it when that one was left since', true, []],
  ])('%s', async (_, leave, expected) => {
    const job = deferred<string>(), { list_profiles } = fake.handlers;
    fake.state.profiles.active = 'work';
    fake.handlers.clone_repo = () => job.promise;
    fake.handlers.list_profiles = () => { throw 'in use'; };
    vi.useFakeTimers();
    try {
      const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
      await boot(() => act(async () => { void app.start(); await vi.advanceTimersByTimeAsync(100); }), () => pass(0));
      act(() => app.store.set({ repoDialog: 'clone' }));
      await pass(0);
      await type($<HTMLInputElement>('#clone-panel input'), 'git@github.com:owner/tool.git');
      await act(async () => { $('#clone-panel').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); });
      fake.handlers.list_profiles = list_profiles;
      await pass(5_000);
      expect($('.profile-name').textContent).toBe('Work');
      if (leave) await act(async () => { void app.switchProfile('default'); await vi.advanceTimersByTimeAsync(100); });
      await act(async () => { job.resolve('/src/tool'); await vi.advanceTimersByTimeAsync(100); });
      expect(tabs()).toEqual(expected);
      expect($('.profile-name').textContent).toBe(leave ? 'Default' : 'Work');
    } finally {
      vi.useRealTimers();
    }
  });

  it('does not open the result in another profile', async () => {
    const job = deferred<string>();
    fake.handlers.clone_repo = () => job.promise;
    await boot();
    await act(async () => app.store.set({ repoDialog: 'clone' }));
    await settle();
    await type($<HTMLInputElement>('#clone-panel input'), 'git@github.com:owner/tool.git');
    await act(async () => { $('#clone-panel').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); });
    await act(() => app.switchProfile('work'));
    await act(async () => job.resolve('/src/tool'));
    await settle();
    expect(tabs()).toEqual([]);
    expect($('#toast').textContent).toContain('tool');
  });

  const from = async (host: string) => { await click([...document.querySelectorAll('.clone-sources button')].find(item => item.textContent === host)!); await settle(); };
  const start = async () => { await boot(); await act(async () => app.store.set({ repoDialog: 'clone' })); await settle(); };
  const repo = (full_name: string) => ({ full_name, clone_url: `https://x/${full_name}.git`, private: true, description: null });

  it('offers the repositories of a connected account by owner, and starts there next time', async () => {
    fake.handlers.github_token_status = () => true;
    fake.handlers.list_account_repos = ({ provider }) => provider === 'github' ? [repo('ann/web'), repo('team/api'), repo('ann/docs')] : [];
    await start();
    await from('GitHub');
    expect(texts('.clone-from h3')).toEqual(['ann', 'team']);
    expect(texts('.clone-from .repo-item-name')).toEqual(['web', 'docs', 'api']);
    await type($<HTMLInputElement>('.clone-from input'), 'API');
    await click($('.clone-from .repo-open'));
    const submit = $<HTMLButtonElement>('.clone-actions [type="submit"]');
    expect([texts('.clone-from .repo-item-name'), document.querySelector<HTMLInputElement>('.clone-target label:last-child input')!.value, submit.disabled]).toEqual([['api'], 'api', false]);
    await from('Codeberg');
    expect([$('.clone-from .empty-state-action').textContent, submit.disabled]).toEqual(['Connect to Codeberg', true]);
    await from('GitHub');
    act(() => app.store.set({ repoDialog: null }));
    await act(async () => app.store.set({ repoDialog: 'clone' }));
    await settle();
    expect(texts('.clone-from .repo-item-name')).toHaveLength(3);
  });

  it('refreshes the list on request, keeping it, the filter and the choice meanwhile', async () => {
    fake.handlers.github_token_status = () => true;
    fake.handlers.list_account_repos = () => [repo('ann/web')];
    await start();
    await from('GitHub');
    await type($<HTMLInputElement>('.clone-filter input'), 'ann');
    await click($('.clone-from .repo-open'));
    const answer = deferred<unknown>(), button = () => $<HTMLButtonElement>('.clone-filter button');
    fake.handlers.list_account_repos = () => answer.promise;
    await click(button());
    await settle();
    expect([texts('.clone-from .repo-item-name'), button().disabled]).toEqual([['web'], true]);
    await act(async () => answer.resolve([repo('ann/new'), repo('ann/web'), repo('team/api')]));
    await settle();
    expect([texts('.clone-from .repo-item-name'), texts('.clone-from .selected .repo-item-name'), button().disabled]).toEqual([['new', 'web'], ['web'], false]);
  });

  it('asks once for the organization of an Azure DevOps token that came without', async () => {
    let organization: string | null = null;
    fake.handlers.azure_token_status = () => true;
    fake.handlers.azure_organization = () => organization;
    fake.handlers.azure_set_organization = args => { if (args.organization !== 'contoso') throw 'not accepted'; organization = args.organization; };
    fake.handlers.list_account_repos = () => [repo('Shop/web')];
    await start();
    await from('Azure DevOps');
    const input = $<HTMLInputElement>('.clone-organization input');
    await type(input, 'wrong');
    await press(input, 'Enter');
    await settle();
    expect($('.clone-organization [role="alert"]').textContent).toBe('not accepted');
    await type(input, 'contoso');
    await click($('.clone-organization button'));
    await settle();
    expect(texts('.clone-from .repo-item-name')).toEqual(['web']);
  });

  it('says why the list could not be loaded, and tries again', async () => {
    fake.handlers.gitlab_token_status = () => true;
    fake.handlers.list_account_repos = () => { throw 'GitLab: offline'; };
    await start();
    await from('GitLab');
    expect($('.clone-from [role="alert"]').textContent).toBe('GitLab: offline');
    fake.handlers.list_account_repos = () => [];
    await click($('.clone-from button'));
    await settle();
    expect($('.clone-from .repo-list').textContent).toBe('This account has no repositories.');
  });
});

describe('going to a remote branch', () => {
  const chip = () => row('origin').parentElement!.querySelector<HTMLElement>('.side-row[title^="origin/main"]')!;
  /** `origin/main` is at another commit than the local one, until merged. */
  const behind = (merge: () => unknown) => {
    const status = fake.handlers.repo_status({}) as Record<string, unknown>;
    let head = oid(3);
    fake.handlers.repo_status = () => ({ ...status, head_oid: head });
    fake.handlers.repo_merge = () => { const result = merge(); head = oid(1); return result; };
  };
  it('moves the local branch there', async () => {
    behind(() => ({ code: 0, stdout: '', stderr: '' }));
    await boot();
    await open('/src/alpha');
    await dblclick(chip());
    await settle();
    expect(fake.calls('repo_merge')).toEqual([{ path: '/src/alpha', oid: 'origin/main', ffOnly: true }]);
    expect(fake.calls('checkout_branch')).toEqual([]); // is on it already
    expect(document.body.textContent).toContain('main is now at origin/main.');
  });
  it('asks how to combine them when both have commits of their own', async () => {
    behind(() => { throw 'fatal: Not possible to fast-forward, aborting.'; });
    await boot();
    await open('/src/alpha');
    await dblclick(chip());
    await settle();
    expect($('[role="dialog"] select')).not.toBeNull();
    await click([...document.querySelectorAll('[role="dialog"] button')].find(button => button.textContent === 'Cancel')!);
  });
  it('leaves a branch alone that is there', async () => {
    await boot();
    await open('/src/alpha');
    await dblclick(chip());
    await settle();
    expect(fake.calls('repo_merge')).toEqual([]);
  });
});

describe('the menu of a changed file', () => {
  const offered = async (index: number) => {
    await menu(document.querySelectorAll('.change-row')[index]);
    return texts('[role="menuitem"]').filter(label => ['Stage', 'Unstage', 'Discard changes…'].includes(label));
  };
  it('stages and unstages, but not a file in conflict', async () => {
    fake.state.entries = [{ Conflicted: { path: 'a.ts', xy: 'UU' } }, { Modified: { path: 'b.ts', xy: 'MM' } }];
    await boot();
    await open('/src/alpha');
    expect(texts('.change-name')).toEqual(['a.ts', 'b.ts', 'a.ts', 'b.ts']);
    expect(await offered(1)).toEqual(['Stage', 'Discard changes…']);
    expect(await offered(3)).toEqual(['Unstage']);
    expect(await offered(0)).toEqual([]);
    expect(await offered(2)).toEqual([]);
  });
});

describe('starting a pull request', () => {
  const start = async (name: string) => {
    await menu(row(name.split('/').pop()!));
    await pick(`Push ${name} and start a pull request`);
  };
  const field = <T extends HTMLElement = HTMLInputElement>(id: string) => $<T>('#create-pull-' + id);

  it('publishes the branch, fills in its only commit and shows the result', async () => {
    fake.handlers.create_pull = ({ title, body, head, base, draft }) => ({ number: 12, title, body, state: 'open', draft, author: { login: 'ann', avatar_url: null },
      source_branch: head, target_branch: base, created_at: '', updated_at: '', url: 'https://x/12', labels: [] });
    await boot();
    await open('/src/alpha');
    await start('feat/search');
    expect(fake.calls('push_repo')).toEqual([{ path: '/src/alpha', remote: 'origin', branch: 'feat/search', setUpstream: true }]);
    expect(fake.calls('pull_commits')[0]).toEqual({ path: '/src/alpha', base: 'refs/remotes/origin/main', head: 'refs/remotes/origin/feat/search' });
    expect([field('title').value, field('body').value, field('base').value]).toEqual(['Add search', 'Across files', 'main']);
    expect([...field<HTMLSelectElement>('base').options].map(option => option.text)).not.toContain('feat/search');
    await type(field('title'), 'Search files');
    await click($('#create-pull input[type="checkbox"]'));
    await click($('#btn-create-pull'));
    await settle();
    expect(fake.calls('create_pull')).toEqual([{ host: hostOf('default'), repo: { owner: 'o', name: 'r' }, head: 'feat/search', base: 'main', title: 'Search files', body: 'Across files', draft: true }]);
    expect($('#create-pull')).toBeNull();
    expect(app.store.get().pullJump).toMatchObject({ repoPath: '/src/alpha', host: hostOf('default'), pr: { number: 12 } });
  });

  it('gives a branch that follows main a place of its own instead of pushing to main', async () => {
    const branches = fake.parts.branches({}) as Array<Record<string, unknown>>;
    fake.parts.branches = () => branches.map(branch => branch.name === 'feat/search' ? { ...branch, upstream: 'origin/main', ahead: 1 } : branch);
    await boot();
    await open('/src/alpha');
    await start('feat/search');
    expect(fake.calls('push_repo')).toEqual([{ path: '/src/alpha', remote: 'origin', branch: 'feat/search', setUpstream: true }]);
    await press($('#create-pull'), 'Escape');
  });

  it('keeps the text after a refusal and when closed', async () => {
    fake.handlers.create_pull = () => { throw 'A pull request already exists'; };
    await boot();
    await open('/src/alpha');
    await start('feat/search');
    await type(field('title'), 'Mine');
    await click($('#btn-create-pull'));
    await settle();
    expect(texts('#create-pull [role="alert"]')).toEqual(['A pull request already exists']);
    await press($('#create-pull'), 'Escape');
    expect($('#create-pull')).toBeNull();
    act(() => unmount(host.host));
    localStorage.clear();
    await boot(); // also after a restart
    await open('/src/alpha');
    await start('feat/search');
    expect(field('title').value).toBe('Mine');
    expect(Object.keys(fake.state.remembered.values)).toContain('gg.pull-draft./src/alpha.feat/search');
    fake.handlers.create_pull = () => ({ number: 5, url: 'https://x/5' });
    await click($('#btn-create-pull'));
    await settle();
    expect(Object.keys(fake.state.remembered.values)).not.toContain('gg.pull-draft./src/alpha.feat/search');
    await start('feat/search');
    expect(field('title').value).toBe('Add search');
    await type(field('title'), 'Other');
    await type(field('title'), '');
    await type(field('body'), '');
    await press($('#create-pull'), 'Escape');
  });

  it('goes to the parent of a fork, and to its website afterwards', async () => {
    const targets = (fake.handlers.pull_targets({ profile: 'default' }) as { targets: object[] }).targets;
    fake.handlers.pull_targets = ({ profile }) => ({ host: hostOf(profile), provider: 'github', targets: [...targets, { repo: { owner: 'up', name: 'r' }, default_branch: 'dev', branches: ['dev', 'feat/search'], remote: null }] });
    fake.handlers.create_pull = () => ({ number: 5, url: 'https://github.com/up/r/pull/5' });
    fake.handlers.open_in_browser = () => null;
    await boot();
    await open('/src/alpha');
    await start('feat/search');
    expect(field<HTMLSelectElement>('repo').selectedOptions[0].text).toBe('up/r');
    expect(field('base').value).toBe('dev');
    await click($('#btn-create-pull'));
    await settle();
    expect(fake.calls('create_pull')[0]).toMatchObject({ repo: { owner: 'up', name: 'r' }, base: 'dev' });
    expect(fake.calls('open_in_browser')).toEqual([{ url: 'https://github.com/up/r/pull/5' }]);
  });

  it('sends no target branch that is not offered any more', async () => {
    fake.handlers.create_pull = () => ({ number: 5, url: 'https://x/5' });
    const create = () => $<HTMLButtonElement>('#btn-create-pull');
    await boot();
    await open('/src/alpha');
    await start('feat/search');
    await type(field('title'), 'Mine');
    await type(field('base'), 'fix/bug');
    await settle();
    expect(create().disabled).toBe(false);
    // Into itself it cannot go.
    await type(field('head'), 'fix/bug');
    await settle();
    expect([field('base').value, create().disabled, create().title]).toEqual(['', true, 'Choose a target branch first.']);
    await press(field('title'), 'Enter', { ctrlKey: true });
    await settle();
    expect(fake.calls('create_pull')).toEqual([]);
    await type(field('base'), 'main');
    await settle();
    await click(create());
    await settle();
    expect(fake.calls('create_pull')).toMatchObject([{ head: 'fix/bug', base: 'main' }]);
  });

  it('has the AI write it, and can stop and undo that', async () => {
    const reply = deferred<string>();
    fake.handlers.ai_generate_pull_request = () => reply.promise;
    await boot();
    act(() => app.store.set({ ai: 'local' }));
    await open('/src/alpha');
    await start('feat/search');
    const button = (text: string) => [...document.querySelectorAll<HTMLButtonElement>('#create-pull-head-row button')].find(node => node.textContent === text)!;
    await type(field('title'), 'closes #7');
    await click(button('Write with AI'));
    expect($<HTMLButtonElement>('#btn-create-pull').disabled).toBe(true);
    await click(button('Stop writing'));
    await act(async () => reply.resolve('Too late'));
    expect(field('title').value).toBe('closes #7');
    // As for an empty answer.
    fake.handlers.ai_generate_pull_request = () => { throw 'the AI answered with nothing'; };
    await click(button('Write with AI'));
    await settle();
    expect([field('title').value, field('body').value]).toEqual(['closes #7', 'Across files']);
    fake.handlers.ai_generate_pull_request = () => 'Find text in files\n\nCloses #7';
    await click(button('Write with AI'));
    await settle();
    expect(fake.calls('ai_generate_pull_request')[2]).toMatchObject({ branch: 'feat/search', into: 'main', draft: 'closes #7\n\nAcross files' });
    expect([field('title').value, field('body').value]).toEqual(['Find text in files', 'Closes #7']);
    await click(button('Undo'));
    expect(field('title').value).toBe('closes #7');
    await type(field('title'), '');
    await type(field('body'), '');
    await press($('#create-pull'), 'Escape');
  });

  it('fetches before saying that there is nothing to merge, and says why it cannot go on', async () => {
    const news = deferred<{ ran: boolean; has_news: boolean }>();
    let total = 0;
    fake.handlers.pull_commits = () => ({ total, commits: [] });
    await boot();
    act(() => app.store.set({ ai: 'local' }));
    await open('/src/alpha');
    const create = () => $<HTMLButtonElement>('#btn-create-pull'), write = () => $<HTMLButtonElement>('#create-pull-head-row button');
    fake.handlers.fetch_in_background = () => news.promise;
    await start('feat/search');
    await type(field('title'), 'Mine');
    expect(texts('#create-pull-commits')).toEqual(['Looking for new commits…']);
    expect(create().disabled).toBe(true);
    await act(async () => news.resolve({ ran: true, has_news: true }));
    await settle();
    const reason = 'Nothing to merge: main already has everything on this branch.';
    expect([create().disabled, create().title, write().disabled, write().title]).toEqual([true, reason, true, reason]);
    await press($('#create-pull'), 'Escape');

    fake.handlers.fetch_in_background = () => { throw 'offline'; };
    await start('feat/search');
    expect([create().disabled, write().disabled]).toEqual([false, true]); // the host may know more
    await press($('#create-pull'), 'Escape');

    total = 1; // a single merge commit
    await start('feat/search');
    expect([create().disabled, write().disabled]).toEqual([false, false]);
    await type(field('title'), '');
    expect(create().title).toBe('It needs a title first.');
    await press($('#create-pull'), 'Escape');
  });

  it('uses the website when the host is not connected', async () => {
    fake.handlers.pull_targets = () => null;
    fake.handlers.open_in_browser = () => null;
    await boot();
    await open('/src/alpha');
    await start('feat/search');
    expect($('#create-pull')).toBeNull();
    expect(fake.calls('open_in_browser')).toEqual([{ url: 'https://github.com/o/r/compare/feat%2Fsearch?expand=1' }]);
  });
});

describe('updating', () => {
  const available = (installable = true) => { fake.handlers.check_for_updates = () => ({ current: '0.1.0', latest: '0.2.0', url: 'https://github.com/x/releases/tag/v0.2.0', installable }); };
  const button = () => $<HTMLButtonElement>('#statusbar .update');
  const dialog = () => document.querySelector('[role="dialog"]');
  const answer = async (label: string) => { await click([...dialog()!.querySelectorAll('button')].find(item => item.textContent === label)!); await settle(); };

  it('downloads while work goes on and installs only when told to', async () => {
    const download = deferred<string>();
    available();
    fake.handlers.download_update = () => download.promise;
    fake.handlers.install_update = () => null;
    await boot();
    await open('/src/alpha');
    await act(() => app.checkForUpdates(false));
    expect(button().textContent).toBe('Update available: v0.2.0.');
    await click(button());
    await settle();
    act(() => fake.emit('update-progress', { received: 30, total: 60 }));
    expect([button().textContent, button().disabled, dialog()]).toEqual(['Downloading update… 50%', true, null]);
    await act(async () => download.resolve('0.2.0'));
    await settle();
    expect(dialog()!.textContent).toContain('GitGud v0.2.0 is ready');
    await answer('Cancel');
    expect(fake.calls('install_update')).toEqual([]);

    await click(button()); // is not downloaded again
    await settle();
    act(() => app.workspace.update('/src/alpha', { busy: ['Pull'] }));
    await answer('Install and restart');
    expect(fake.calls('install_update')).toEqual([]);
    expect(document.body.textContent).toContain('Git is still working.');

    act(() => app.workspace.update('/src/alpha', { busy: [] }));
    await click(button());
    await settle();
    await answer('Install and restart');
    expect([fake.calls('download_update').length, fake.calls('install_update').length]).toEqual([1, 1]);
  });

  it('asks before it loses what was typed into a file in conflict', async () => {
    available();
    fake.handlers.download_update = () => '0.2.0';
    fake.handlers.install_update = () => null;
    fake.state.conflicts = [{ xy: 'UU', path: 'x.ts', worktree: 'x', binary: false, has_markers: true, has_base: true, has_ours: true, has_theirs: true }];
    await boot();
    await open('/src/alpha');
    await act(() => app.checkForUpdates(false));
    await click([...document.querySelectorAll('.conflict-actions button')].find(node => node.textContent === 'Edit')!);
    await type($<HTMLTextAreaElement>('#conflict-edit-input'), 'solved');
    const press = async (label: string) => { await click([...document.querySelectorAll('.gg-modal-card button')].find(item => item.textContent === label)!); await settle(); };
    // The download was started before.
    await act(async () => { void app.installUpdate(); });
    await settle();
    await press('Install and restart');
    expect($('.gg-modal-card').textContent).toContain('Conflicts not saved');
    await press('Cancel');
    expect(fake.calls('install_update')).toEqual([]);
    await act(async () => { void app.installUpdate(); });
    await settle();
    await press('Install and restart');
    await press('Close and lose it');
    expect(fake.calls('install_update')).toHaveLength(1);
  });

  it('says in the language of the page what the backend still waits for', async () => {
    available();
    fake.handlers.download_update = () => '0.2.0';
    await boot();
    await act(() => app.checkForUpdates(false));
    for (const [reason, text] of [
      ['busy: git', 'Git is still working. Install the update when it is done.'],
      ['busy: sign-in', 'A sign-in in the browser is not finished.'],
      ['busy: request', 'Something is still being sent to a server.'],
      ['The installer could not be started: blocked', 'The installer could not be started: blocked'],
    ]) {
      fake.handlers.install_update = () => { throw reason; };
      await click(button());
      await settle();
      await answer('Install and restart');
      expect(document.body.textContent).toContain(text);
      expect(document.body.textContent).not.toContain('busy:');
    }
    expect([fake.calls('download_update').length, fake.calls('install_update').length]).toEqual([1, 4]);
  });

  it('says in the language of the page what went wrong', async () => {
    fake.handlers.check_for_updates = () => { throw 'update: unreachable: 503: busy'; };
    await boot();
    await act(() => app.checkForUpdates(true));
    expect(document.body.textContent).toContain('The update server could not be reached: 503: busy');

    available();
    await act(() => app.checkForUpdates(false));
    fake.handlers.download_update = () => { throw 'update: stalled'; };
    await click(button());
    await settle();
    expect(document.body.textContent).toContain('The download was given up, because nothing arrived any more.');

    fake.handlers.download_update = () => '0.2.0';
    fake.handlers.install_update = () => { throw 'update: notStarted: blocked'; };
    await click(button());
    await settle();
    await answer('Install and restart');
    expect(document.body.textContent).toContain('The installer could not be started: blocked');
    for (const [name, text] of [
      ['upToDate', 'GitGud is up to date already.'],
      ['notDownloaded', 'The update has not been downloaded yet.'],
      ['unsavedText', 'would be lost'],
    ]) {
      fake.handlers.install_update = () => { throw 'update: ' + name; };
      await click(button());
      await settle();
      await answer('Install and restart');
      expect(document.body.textContent).toContain(text);
    }
    expect(document.body.textContent).not.toContain('update:');
  });

  it('says why a download failed and can try again', async () => {
    available();
    fake.handlers.download_update = () => { throw 'The update was refused, because its signature is not valid'; };
    await boot();
    await act(() => app.checkForUpdates(false));
    await click(button());
    await settle();
    expect(document.body.textContent).toContain('its signature is not valid');
    expect([button().disabled, dialog()]).toEqual([false, null]);
  });

  it('opens the release page for a copy that was not installed', async () => {
    available(false);
    fake.handlers.open_in_browser = () => null;
    await boot();
    await act(() => app.checkForUpdates(false));
    await click(button());
    await settle();
    expect(fake.calls('open_in_browser').length).toBe(1);
    expect(fake.calls('download_update')).toEqual([]);
  });
});

describe('about', () => {
  const choices = () => [...document.querySelectorAll<HTMLElement>('.about-links button')];
  const version = () => [...document.querySelectorAll('#statusbar .status-button')].at(-1)!;

  it('opens from the version, offline too, and leads to the right pages', async () => {
    fake.handlers.check_for_updates = () => { throw 'offline'; };
    fake.handlers.open_in_browser = () => null;
    await boot();
    await act(() => app.checkForUpdates(false));
    expect(version().textContent).toBe('v0.1.0');
    await click(version());
    expect($('#about header').textContent).toBe('GitGud 0.1.0Windows 11 24H2 (26100), Git 2.56.1');
    for (const choice of choices()) await click(choice);
    expect(fake.calls('open_in_browser').map(call => call.url.split('&')[0])).toEqual([
      'https://github.com/WoozChucky/GitGud/issues/new?template=bug_report.yml',
      'https://github.com/WoozChucky/GitGud/issues/new?template=feature_request.yml',
      'https://woozchucky.github.io/GitGud/',
      'https://github.com/WoozChucky/GitGud',
    ]);
    expect(new URL(fake.calls('open_in_browser')[0].url).searchParams.get('output')).toBe('frozen for 900 ms');
    await press(document.activeElement!, 'Escape');
    expect($('#about')).toBeNull();
  });

  it('opens from the settings, and works without details about the computer', async () => {
    fake.handlers.about = () => { throw 'no'; };
    await boot();
    await act(async () => app.store.set({ settingsTab: 'general' }));
    await click($('.set-about'));
    expect(choices()).toHaveLength(4);
    expect($('#about h3').textContent).toBe('GitGud');
    await press(document.activeElement!, 'Escape');
    expect([$('#about'), app.store.get().settingsTab]).toEqual([null, 'general']);
  });
});

describe('connecting Azure DevOps', () => {
  const input = (name: string) => $<HTMLInputElement>(`[role="dialog"] input[name="${name}"]`);
  const start = async (status: unknown) => {
    fake.handlers.integrations_status = () => status;
    fake.handlers.bitbucket_token_status = fake.handlers.azure_token_status = () => false;
    fake.handlers.hosting_servers = fake.handlers.oauth_client_ids = () => ({ github: null, gitlab: null });
    fake.handlers.jira_status = () => ({ site_url: null, email: null });
    fake.handlers.trello_status = () => ({ api_key: null });
    fake.handlers.azure_organization = () => null;
    await boot();
    await open('/src/alpha');
    act(() => app.store.set({ settingsTab: 'integrations' }));
    await settle();
    const card = [...document.querySelectorAll('.set-card')].find(node => node.querySelector('strong')?.textContent === 'Azure DevOps')!;
    await click(card.querySelector('.btn-primary')!);
    await settle();
  };

  it('asks for the organization, known from the open repository', async () => {
    fake.handlers.azure_connect = () => 'Ann';
    await start({ provider: 'azure-devops', repo: { owner: 'contoso/My Project', name: 'app' }, has_token: false });
    expect(input('organization').value).toBe('contoso');
    fake.handlers.open_in_browser = () => null;
    await click($('[role="dialog"] .gg-form-link'));
    expect(fake.calls('open_in_browser')).toEqual([{ url: 'https://dev.azure.com/contoso/_usersSettings/tokens' }]);
    await type(input('token'), ' secret ');
    await click($('[role="dialog"] [type="submit"]'));
    await settle();
    expect(fake.calls('azure_connect')).toEqual([{ profile: 'default', organization: 'contoso', token: 'secret' }]);
    expect($('[role="dialog"]')).toBeNull();
  });

  it('needs one typed for any other repository, and keeps the form when refused', async () => {
    fake.handlers.azure_connect = () => { throw 'not accepted'; };
    await start({ provider: 'github', repo: { owner: 'o', name: 'r' }, has_token: false });
    expect(input('organization').value).toBe('');
    await type(input('token'), 'secret');
    expect($<HTMLButtonElement>('[role="dialog"] [type="submit"]').disabled).toBe(true);
    await type(input('organization'), 'contoso');
    await click($('[role="dialog"] [type="submit"]'));
    await settle();
    expect($('[role="dialog"] [role="alert"]').textContent).toBe('not accepted');
    await press(input('token'), 'Escape');
  });
});

describe('remembered passwords', () => {
  const rows = () => texts('#remembered .set-card-main');
  it('are listed in the settings and can be forgotten', async () => {
    const settings = fake.handlers.get_settings({}) as object;
    let remembered = [{ kind: 'u', target: 'https://git.test' }, { kind: 'pw', target: 'https://ann@git.test' }];
    fake.handlers.get_settings = () => ({ ...settings, remembered });
    fake.handlers.bitbucket_token_status = fake.handlers.azure_token_status = () => false;
    fake.handlers.hosting_servers = fake.handlers.oauth_client_ids = () => ({ github: null, gitlab: null });
    fake.handlers.jira_status = () => ({ site_url: null, email: null });
    fake.handlers.trello_status = () => ({ api_key: null });
    await boot();
    act(() => app.store.set({ settingsTab: 'integrations' }));
    await settle();
    expect(rows()).toEqual(['https://git.testUsername', 'https://ann@git.testPassword']);

    fake.handlers.forget_credential = () => { throw 'the store is locked'; };
    await click(labelled('Forget https://ann@git.test'));
    await settle();
    expect(document.body.textContent).toContain('the store is locked');
    expect(rows()).toHaveLength(2);

    fake.handlers.forget_credential = ({ kind }) => { remembered = remembered.filter(entry => entry.kind !== kind); };
    await click(labelled('Forget https://ann@git.test'));
    await settle();
    expect(fake.calls('forget_credential').at(-1)).toEqual({ profile: 'default', kind: 'pw', target: 'https://ann@git.test' });
    expect(rows()).toEqual(['https://git.testUsername']);
    await click(labelled('Forget https://git.test'));
    await settle();
    expect($('#remembered').textContent).toContain('Nothing is remembered.');
  });
});

describe('notifications', () => {
  const bell = () => $('#notice-bell > button');
  const count = () => $('.notice-count')?.textContent ?? null;
  const show = async () => { await click(bell()); };
  const pull = (number: number) => ({ number, title: 'Fix it', state: 'open', draft: false, author: { login: 'ann', avatar_url: null }, body: '', source_branch: 'fix/bug', target_branch: 'main', created_at: '', updated_at: '', url: 'https://x/' + number, labels: [], head_commit: 'abc' });
  const about = { path: '/src/alpha', repo: 'alpha' };

  it('are listed under the bell, kept over a restart, and can be read, filtered and deleted', async () => {
    await boot();
    expect([count(), bell().title]).toEqual([null, 'Notifications']);
    act(() => { app.notices.add({ kind: 'issue', ...about, number: 4, title: 'Broken', author: 'bob', url: 'https://x/4' }); app.notices.add({ kind: 'commits', ...about, upstream: 'origin/main', count: 1 }); });
    act(() => app.fail('git broke'));
    expect([count(), bell().title]).toEqual(['2', 'Notifications, 2 unread']);
    act(() => unmount(host.host));
    await boot();
    await show();
    expect(texts('.notice-text')).toEqual(['git broke', 'origin/main has 1 commit you do not have yet.', 'bob opened issue #4: Broken']);
    await click($('[aria-label="Mark as read"]'));
    expect(count()).toBe('1');
    await click([...document.querySelectorAll('.notice-filter')][1]);
    expect(texts('.notice-text')).toEqual(['bob opened issue #4: Broken']);
    await click(labelled('Mark all as read'));
    expect([count(), $('#notices .hint').textContent]).toEqual([null, 'Nothing unread.']);
    await click([...document.querySelectorAll('.notice-filter')][0]);
    await click($('.notice [aria-label="Delete"]'));
    expect(texts('.notice-text')).toHaveLength(2);
    await click(labelled('Delete all'));
    expect(texts('.notice-text')).toEqual([]);
    await press(document.body, 'Escape');
    expect($('#notices')).toBeNull();
  });

  it('lead to the pull request, or to its page once it is no longer open', async () => {
    fake.handlers.open_url = () => null;
    await boot();
    connected();
    fake.handlers.repo_pulls = () => [pull(12)];
    fake.handlers.repo_pr_comments = () => ({ comments: [], has_more: false });
    fake.handlers.repo_pr_reviews = () => [];
    fake.handlers.repo_pr_stack = () => ({ parent: null, children: [] });
    act(() => { for (const number of [11, 12]) app.notices.add({ kind: 'pull', ...about, number, title: 'Fix it', author: 'ann', url: 'https://x/' + number }); });
    await show();
    await click($('.notice-body'));
    await settle();
    expect([activeTab(), app.store.get().pullJump?.pr.number, count(), $('#notices')]).toEqual(['alpha', 12, '1', null]);
    const web = vi.spyOn(app.commands, 'openWeb').mockImplementation(() => {});
    await show();
    await click([...document.querySelectorAll('.notice-body')][1]);
    await settle();
    expect(web).toHaveBeenCalledWith('https://x/11');
    // The one with this number now is of another repository.
    act(() => app.notices.add({ kind: 'pull', ...about, number: 12, title: 'Fix it', author: 'ann', url: 'https://before/12' }));
    await show();
    await click($('.notice-body'));
    await settle();
    expect(web).toHaveBeenLastCalledWith('https://before/12');
  });

  it('count new commits as read once they are pulled', async () => {
    await boot();
    await open('/src/alpha');
    const status = app.workspace.repo('/src/alpha')!.status!;
    act(() => app.workspace.update('/src/alpha', { status: { ...status, behind: 3 } }));
    act(() => app.notices.add({ kind: 'commits', ...about, upstream: 'origin/main', count: 3 }));
    expect(count()).toBe('1');
    act(() => app.workspace.update('/src/alpha', { status: { ...status, behind: 0 } }));
    expect(count()).toBeNull();
  });

  it('come from the open repositories, as one line when there are many', async () => {
    fake.state.sessions.default = { tabs: [{ path: '/src/alpha', alias: null }], active: '/src/alpha' };
    localStorage.setItem('gg.news.default', '{"/src/alpha":{"pulls":1,"issues":0}}');
    connected();
    fake.handlers.repo_pulls = () => [2, 3, 4, 5, 6, 7].map(pull);
    fake.handlers.repo_issues = () => [pull(8)];
    await boot();
    await show();
    expect(texts('.notice-text')).toEqual(['ann opened issue #8: Fix it', '6 new pull requests']);
  });

  it('belong to the profile', async () => {
    await boot();
    act(() => app.notices.add({ kind: 'commits', ...about, upstream: 'origin/main', count: 3 }));
    await act(() => app.switchProfile(fake.state.profiles.profiles[1].id));
    await settle();
    expect(count()).toBeNull();
  });

  it('tell about a new version once, also when it comes out while the app is open', async () => {
    const versions = (latest: string | null) => { fake.handlers.check_for_updates = () => ({ current: '0.1.0', latest, url: 'https://x', installable: true }); };
    await boot();
    versions(null);
    vi.useFakeTimers();
    try {
      app.watchForUpdates();
      const pass = (hours: number) => act(() => vi.advanceTimersByTimeAsync(hours * 3_600_000));
      await pass(1);
      expect([fake.calls('check_for_updates').length, count()]).toEqual([1, null]);
      versions('0.2.0');
      await pass(4);
      expect([fake.calls('check_for_updates').length, count()]).toEqual([2, '1']);
      act(() => app.notices.clear());
      await pass(8);
      expect(count()).toBeNull();
    } finally { vi.useRealTimers(); }
  });
});

describe('going back and forward', () => {
  const mouse = async (button: number, target: Element = document.body) => {
    await act(async () => { for (const kind of ['mousedown', 'mouseup']) target.dispatchEvent(new MouseEvent(kind, { button, bubbles: true, cancelable: true })); });
    await settle();
  };
  const back = () => mouse(3), forward = () => mouse(4);
  let clock: number;
  const later = async (step: () => unknown) => { clock += 1000; await act(async () => { await step(); }); await settle(); };
  const repo = () => app.workspace.repo(app.workspace.store.get().active!)!;
  const commit = () => { const { selection } = repo(); return selection.kind === 'commit' ? selection.row.oid : null; };
  const select = (n: number) => app.workspace.selectCommit('/src/alpha', oid(n));

  beforeEach(async () => {
    clock = 1_000_000;
    vi.spyOn(Date, 'now').mockImplementation(() => clock);
    fake.state.entries = [{ Untracked: { path: 'src/new.ts' } }];
    // What the opened files and settings hold is not looked at here.
    for (const command of ['commit_file_sides', 'repo_diff_hunks', 'ai_get_config']) fake.handlers[command] = () => { throw 'not needed'; };
    await boot();
    await later(() => app.openRepo('/src/alpha'));
  });
  afterEach(() => vi.restoreAllMocks());

  it('returns to commits, their files, other repositories and pages', async () => {
    await later(() => select(2));
    await later(() => app.workspace.update('/src/alpha', { commitFile: 'src/a.ts' }));
    await later(() => app.openRepo('/src/beta'));
    await later(() => app.store.set({ settingsTab: 'ai' }));
    await back();
    expect([app.store.get().settingsTab, activeTab()]).toEqual([null, 'beta']);
    await back();
    expect([activeTab(), commit(), repo().commitFile]).toEqual(['alpha', oid(2), 'src/a.ts']);
    await back();
    expect([commit(), repo().commitFile]).toEqual([oid(2), null]);
    await back();
    expect(commit()).toBeNull();
    await forward();
    await forward();
    await forward();
    await forward();
    expect(app.store.get().settingsTab).toBe('ai');
    await forward();
    expect(app.store.get().settingsTab).toBe('ai');
    await press(document.body, 'ArrowLeft', { altKey: true });
    expect([app.store.get().settingsTab, activeTab()]).toEqual([null, 'beta']);
  });

  it('forgets what was ahead once something else is opened', async () => {
    await later(() => select(2));
    await back();
    await later(() => select(1));
    await forward();
    expect(commit()).toBe(oid(1));
    await back();
    expect(commit()).toBeNull();
  });

  it('counts commits passed with a held arrow key as one step', async () => {
    await later(() => select(1));
    await later(() => select(2));
    await act(async () => { select(3); });
    await back();
    expect(commit()).toBe(oid(1));
  });

  it('skips closed repositories and files without changes', async () => {
    await later(() => app.workspace.update('/src/alpha', { changedFile: { path: 'src/new.ts', side: 'unstaged' } }));
    await later(() => app.openRepo('/src/beta'));
    await later(() => app.openRepo('/src/gamma'));
    await later(() => app.workspace.close('/src/beta'));
    await back();
    expect([activeTab(), repo().changedFile?.path]).toEqual(['alpha', 'src/new.ts']);
    await forward();
    fake.state.entries = [];
    await later(() => app.workspace.refresh('/src/alpha'));
    await back();
    expect([activeTab(), repo().changedFile]).toEqual(['alpha', null]);
  });

  it('leaves menus and dialogs alone', async () => {
    await later(() => select(2));
    act(() => app.store.set({ repoDialog: 'find' }));
    await back();
    expect([commit(), $('#repo-dialog')]).toEqual([oid(2), expect.anything()]);
  });
});

describe('what is sent with an account', () => {
  const pull = { number: 7, title: 'Seven', state: 'open', draft: false, author: { login: 'ann', avatar_url: null }, body: '', source_branch: 'x', target_branch: 'main', created_at: '', updated_at: '', url: 'https://x/7', labels: [], head_commit: 'abc' };
  const ticket = { key: 'GUD-1', title: 'One', state: 'open', status: 'To Do', status_category: 'new', issue_type: 'Bug', project_key: 'GUD', project_name: 'GitGud', author: pull.author, assignee: null, created_at: '', updated_at: '', url: 'https://x/1', labels: [], description: null, transitions: [{ id: '1', name: 'Start', to_status: 'Doing' }] };
  const OTHER = 'Nothing was sent or changed, because another profile is active by now.';
  /** Both profiles have the repository open and accounts of their own. */
  const start = async () => {
    connected();
    const tabs = { tabs: [{ path: '/src/alpha', alias: null }], active: '/src/alpha' };
    fake.state.sessions.default = tabs; fake.state.sessions.work = structuredClone(tabs);
    const account = ({ profile }: { profile?: string }) => ({ account: { profile, tracker: 'jira', login: 'login of ' + profile } });
    Object.assign(fake.handlers, {
      repo_pulls: () => [pull], repo_pr: () => pull, repo_pr_comments: () => ({ comments: [], has_more: false }), repo_pr_reviews: () => [], repo_pr_stack: () => ({ parent: null, children: [] }), repo_pr_merge: () => null, repo_pr_comment: () => null, repo_pr_review: () => null,
      repo_issues: () => [{ ...pull, assignees: [] }], repo_issue_comments: () => ({ comments: [], has_more: false }), repo_issue_comment: () => null,
      jira_token_status: () => true, jira_status: account, jira_list: () => [ticket], jira_issue: () => ticket, jira_list_comments: () => ({ comments: [], has_more: false }), jira_add_comment: () => null, jira_transition: () => null,
      ai_get_config: () => ({ providers: [], active: null }), create_pull: () => pull,
    });
    await boot();
  };
  const section = async (id: string) => { if (!$(`#section-${id}.open`)) await click($(`#section-${id} .side-toggle`)); await settle(); };
  const openPull = async () => { await section('pulls'); await click($('.pulls-row')); await settle(); };
  const openIssue = async () => { await section('issues'); await click($('#issues-list .pulls-row')); await settle(); };
  const openTicket = async () => { await section('jira'); await click($('#jira-list .pulls-row')); await settle(); };
  const write = (id: string) => type($<HTMLTextAreaElement>(id), 'for the first profile');
  const kinds: Array<[string, string, () => Promise<void>, string, (() => Promise<void>)?, string?]> = [
    ['a comment on a pull request', 'repo_pr_comment', openPull, '#btn-pr-comment', () => write('#pr-comment-input'), '#pr-comment-input'],
    ['a review', 'repo_pr_review', openPull, '#btn-review-comment', () => write('#pr-review-input'), '#pr-review-input'],
    ['a merge', 'repo_pr_merge', openPull, '#btn-pr-merge'],
    ['a comment on an issue', 'repo_issue_comment', openIssue, '#btn-issue-comment', () => write('#issue-comment-input'), '#issue-comment-input'],
    ['a comment in Jira', 'jira_add_comment', openTicket, '#btn-jira-comment', () => write('#jira-comment-input'), '#jira-comment-input'],
    ['a step in Jira', 'jira_transition', openTicket, '#btn-jira-transition'],
  ];
  /** Another profile is active in the backend, and the first still shows. */
  const switching = async () => {
    const slow = deferred<void>(), answer = fake.handlers.switch_profile;
    fake.handlers.switch_profile = async args => { answer(args); await slow.promise; };
    let done!: Promise<void>;
    await act(async () => { done = app.switchProfile('work'); });
    await settle();
    expect([app.store.get().profile, fake.state.profiles.active]).toEqual(['default', 'work']);
    return () => act(async () => { slow.resolve(); await done; });
  };
  const by = (command: string) => { const [args] = fake.calls(command) as Array<{ host?: { profile: string }; account?: { profile: string } }>; return (args.host ?? args.account)!.profile; };

  it.each(kinds)('%s is refused, told and kept while another profile is being opened', async (_, command, show, button, fill, input) => {
    await start();
    const answer = vi.fn();
    fake.handlers[command] = answer;
    await show();
    await fill?.();
    const arrive = await switching();
    await click($(button));
    const confirm = $('.gg-modal-card .btn-primary, .gg-modal-card .btn-danger');
    if (confirm) await click(confirm);
    await settle();
    expect(by(command)).toBe('default');
    expect(answer).not.toHaveBeenCalled();
    expect($('#toast.error').textContent).toBe(OTHER);
    if (input) expect($<HTMLTextAreaElement>(input).value).toBe('for the first profile');
    await arrive();
    await settle();
    // Not visible in the other profile, and still there in its own.
    if (!input) return;
    await show();
    expect($<HTMLTextAreaElement>(input).value).toBe('');
    await act(() => app.switchProfile('default'));
    await settle();
    if (!$(input)) await show();
    expect($<HTMLTextAreaElement>(input).value).toBe('for the first profile');
  });

  it.each(kinds)('%s keeps the account it was sent with when another profile is opened after it', async (_, command, show, button, fill, input) => {
    await start();
    const slow = deferred<null>();
    fake.handlers[command] = () => slow.promise;
    await show();
    await fill?.();
    await click($(button));
    const confirm = $('.gg-modal-card .btn-primary, .gg-modal-card .btn-danger');
    if (confirm) await click(confirm);
    await settle();
    await act(() => app.switchProfile('work'));
    await settle();
    expect(by(command)).toBe('default');
    await act(async () => slow.reject('offline'));
    await settle();
    if (!input) return;
    await act(() => app.switchProfile('default'));
    await settle();
    if (!$(input)) await show();
    expect($<HTMLTextAreaElement>(input).value).toBe('for the first profile');
    expect(fake.calls(command)).toHaveLength(1);
  });

  it('a new pull request is refused, told and keeps its text while another profile is being opened', async () => {
    await start();
    const create = vi.fn();
    fake.handlers.create_pull = create;
    await menu(row('search'));
    await pick('Push feat/search and start a pull request');
    await type($<HTMLInputElement>('#create-pull-title'), 'for the first profile');
    const arrive = await switching();
    await click($('#btn-create-pull'));
    await settle();
    expect([by('create_pull'), $('#create-pull .gg-form-error').textContent, $<HTMLInputElement>('#create-pull-title').value]).toEqual(['default', OTHER, 'for the first profile']);
    expect(create).not.toHaveBeenCalled();
    await arrive();
    if ($('#create-pull')) await press($('#create-pull'), 'Escape');
  });

  it('connects, disconnects and signs in for the profile that was shown, or not at all', async () => {
    await start();
    const wrote = vi.fn(() => 'Ann');
    const names = ['github', 'gitlab', 'codeberg', 'bitbucket', 'azure', 'trello'];
    for (const name of names) fake.handlers[name + '_token_status'] = () => name === 'gitlab';
    Object.assign(fake.handlers, {
      hosting_servers: () => ({ github: null, gitlab: null }), oauth_client_ids: () => ({ github: 'id', gitlab: null }), trello_status: () => ({ account: null, api_key: null }), azure_organization: () => null,
      github_connect: wrote, gitlab_disconnect: wrote, oauth_login: wrote, oauth_cancel: () => null, hosting_set_server: wrote,
    });
    act(() => app.store.set({ settingsTab: 'integrations' }));
    await settle();
    const button = (service: string, label: string) => {
      const card = [...document.querySelectorAll('.set-card')].find(node => node.querySelector('strong')?.textContent === service)!;
      return [...card.querySelectorAll('button')].find(item => item.textContent === label)!;
    };
    await click(button('GitHub', 'Connect'));
    await settle();
    await type($<HTMLInputElement>('[role="dialog"] input[name="token"]'), 'secret');
    const arrive = await switching();
    await click($('.gg-modal-card .btn-primary'));
    await settle();
    expect([$('.gg-modal-card .gg-form-error').textContent, $<HTMLInputElement>('[role="dialog"] input[name="token"]').value]).toEqual([OTHER, 'secret']);
    await press($('.gg-modal-card'), 'Escape');
    await click(button('GitLab', 'Disconnect'));
    await click($('.gg-modal-card .btn-danger'));
    await settle();
    expect($('#toast.error').textContent).toBe(OTHER);
    await click(button('GitHub', 'Sign in with browser'));
    await settle();
    expect(document.body.textContent).toContain(OTHER);
    for (const command of ['github_connect', 'gitlab_disconnect', 'oauth_login']) expect(fake.calls(command), command).toMatchObject([{ profile: 'default' }]);
    expect(wrote).not.toHaveBeenCalled();
    await arrive();
  });

  it('is told in words when the account was replaced', async () => {
    await start();
    fake.handlers.repo_pr_comment = () => { throw OTHER_ACCOUNT; };
    await openPull();
    await write('#pr-comment-input');
    await click($('#btn-pr-comment'));
    await settle();
    expect($('#toast.error').textContent).toBe('Nothing was sent or changed, because the account is not the one this was loaded with. Refresh and try again.');
    expect($<HTMLTextAreaElement>('#pr-comment-input').value).toBe('for the first profile');
  });

  const alpha = '/src/alpha';
  const doings: Array<[string, string, () => Promise<unknown>]> = [
    ['a fetch', 'fetch_remote', () => app.commands.fetch(alpha)],
    ['a fetch of all', 'fetch_remote', () => app.commands.bulk('fetch')],
    ['a pull', 'pull_repo', () => app.commands.pull(alpha)],
    ['a push', 'push_repo', () => app.commands.push(alpha)],
    ['pushing the tags', 'repo_push_tags', () => app.commands.pushTags(alpha)],
    ['going on with a rebase', 'repo_stopped_continue', () => app.commands.continueOperation(alpha, { kind: 'rebase' } as never)],
    ['staging', 'stage_files', () => app.commands.stage(alpha, [{ path: 'b.txt', kind: 'untracked', label: '+', xy: '??' }])],
  ];
  it.each(doings)('%s waits while another profile is being opened, is dropped then, and that is told', async (_, command, run) => {
    await start();
    fake.handlers[command] = () => done;
    const arrive = await switching();
    let ran!: Promise<unknown>;
    await act(async () => { ran = run(); });
    await settle();
    expect(fake.calls(command)).toEqual([]);
    await arrive();
    await act(async () => { await ran; });
    expect([fake.calls(command), $('#toast.error').textContent]).toEqual([[], OTHER]);
    // In the profile that is there now all of them work.
    await act(async () => { await run(); });
    expect(fake.calls(command)).toHaveLength(1);
  });
  it('a fetch is made after all when the other profile cannot be opened', async () => {
    await start();
    const answer = deferred<void>();
    fake.handlers.switch_profile = () => answer.promise;
    let switched!: Promise<void>, fetched!: Promise<boolean>;
    await act(async () => { switched = app.switchProfile('work'); });
    await settle();
    await act(async () => { fetched = app.commands.fetch(alpha); });
    expect(fake.calls('fetch_remote')).toEqual([]);
    await act(async () => { answer.reject('work.toml is in use'); await switched; await fetched; });
    expect(fake.calls('fetch_remote')).toHaveLength(1);
  });
  it('what Git does goes out for the profile that showed when it was asked for', async () => {
    await start();
    fake.handlers.fetch_remote = fake.handlers.repo_revert = () => done;
    await act(async () => { await app.commands.fetch(alpha); await app.setFavorite('/src/delta', true); });
    await act(() => app.switchProfile('work'));
    await open(alpha);
    await act(async () => { await app.commands.fetch(alpha); });
    expect([fake.profiles('fetch_remote'), fake.profiles('add_favorite')]).toEqual([['default', 'work'], ['default']]);
    // The first tabs come back before anybody chose one.
    expect(fake.profiles('open_repo').at(-1)).toBe('work');
  });
  it('fetches of all repositories end with the profile they were for', async () => {
    await start();
    await open('/src/beta');
    const first = deferred<unknown>();
    fake.handlers.fetch_remote = () => first.promise;
    let ran!: Promise<void>;
    await act(async () => { ran = app.commands.bulk('fetch'); });
    await act(() => app.switchProfile('work'));
    await act(async () => { first.resolve(done); await ran; });
    expect(fake.calls('fetch_remote')).toHaveLength(1);
  });
  it('a new remote is not fetched with the logins of the next profile', async () => {
    await start();
    const added = deferred<null>();
    fake.handlers.add_remote = () => added.promise;
    act(() => { void app.commands.addRemote(alpha); });
    await type($<HTMLInputElement>('.gg-modal-card input[name="name"]'), 'fork');
    await type($<HTMLInputElement>('.gg-modal-card input[name="url"]'), 'https://x/fork.git');
    await click($('.gg-modal-card .btn-primary'));
    await act(() => app.switchProfile('work'));
    await act(async () => added.resolve(null));
    await settle();
    expect(fake.calls('fetch_remote')).toEqual([]);
  });
  it('nothing is cloned, fetched, opened or marked for the next profile while it is being opened', async () => {
    await start();
    act(() => app.store.set({ repoDialog: 'clone' }));
    await settle();
    await type($<HTMLInputElement>('#clone-panel input'), 'https://x/tool.git');
    const opened = fake.calls('open_repo').length, arrive = await switching();
    const read = ['list_recent', 'list_favorites'].map(command => fake.calls(command).length);
    await act(async () => { $('#clone-panel').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true })); });
    await settle();
    expect($('.clone-main').parentElement!.textContent).toContain(OTHER);
    for (const [command, run] of [
      ['add_favorite', () => app.setFavorite('/src/delta', true)],
      ['remove_favorite', () => app.setFavorite('/src/beta', false)],
      ['remove_recent', () => app.changeSaved('remove_recent', { path: '/src/beta' })],
      ['open_repo', () => app.openRepo('/src/delta')],
      ['fetch_in_background', () => app.shell().invoke('fetch_in_background', { path: alpha }).catch(app.fail)],
    ] as Array<[string, () => Promise<unknown>]>) {
      act(() => app.notify('nothing yet'));
      await act(async () => { await run(); });
      expect([command, $('#toast.error').textContent]).toEqual([command, OTHER]);
      expect(fake.calls(command).length, command).toBe(command === 'open_repo' ? opened : 0);
    }
    expect(fake.calls('clone_repo')).toEqual([]);
    // Nor are the lists read again: they would be those of the next one.
    expect(['list_recent', 'list_favorites'].map(command => fake.calls(command).length)).toEqual(read);
    await arrive();
    await act(async () => { await app.setFavorite('/src/delta', true); });
    expect(fake.calls('add_favorite')).toEqual([{ path: '/src/delta' }]);
  });

  it('does not save preferences of one profile in another', async () => {
    await start();
    const save = vi.fn();
    fake.handlers.set_ui_settings = save;
    const arrive = await switching();
    await act(() => app.updateUi(ui => { ui.locale = 'es'; }));
    expect(save).not.toHaveBeenCalled();
    expect(app.store.get().ui?.locale).toBe('en');
    await arrive();
  });
});

describe('the native interface', () => {
  const FIT = { running: 'web', chosen: 'web', installed: true, paused: false, failure: null, offer: true };
  const card = () => document.querySelector('.native-card');
  const button = (name: string) => [...document.querySelectorAll<HTMLButtonElement>('.native-card button')].find(node => node.textContent === name)!;
  const noNews = () => ({ current: '0.1.5', latest: null, url: null, installable: false });
  const bell = async () => { await click($('#notice-bell > button')); };
  /** Up to the moment at which native may be offered. */
  async function wait(state: Record<string, unknown> = FIT, update: () => unknown = noNews) {
    vi.useFakeTimers();
    fake.handlers.interface_state = () => state;
    fake.handlers.check_for_updates = update;
    await show();
    await act(async () => { void app.start(); app.watchForUpdates(); await vi.advanceTimersByTimeAsync(3500); });
    vi.useRealTimers();
  }
  beforeEach(() => { fake.handlers.answer_offer = () => null; });
  // One that worked holds the keys for good.
  afterEach(() => { vi.useRealTimers(); app.interfaces.store.set({ changing: false }); });

  it('is offered until it is answered', async () => {
    await wait();
    expect(card()!.closest('[role="status"]')).not.toBeNull();
    expect(card()!.textContent).toContain('Preview');
    expect(app.notices.store.get().items.map(({ kind, read }) => ({ kind, read }))).toEqual([{ kind: 'native', read: false }]);
    await open('/src/alpha');
    expect(card()).not.toBeNull();
    expect(fake.calls('answer_offer')).toEqual([]);
    await click(button('No thanks'));
    expect(card()).toBeNull();
    expect(fake.calls('answer_offer')).toEqual([{ answer: 'declined' }]);
    expect(app.notices.store.get().items[0].read).toBe(true);
  });

  it('does not take the keyboard', async () => {
    await wait({ ...FIT, offer: false });
    await open('/src/alpha');
    const field = $<HTMLInputElement>('#commit-summary, #commit-form input, textarea');
    field.focus();
    expect(document.activeElement).toBe(field);
    fake.handlers.interface_state = () => FIT;
    await act(() => app.interfaces.offer());
    expect(card()).not.toBeNull();
    expect(document.activeElement).toBe(field);
  });

  it('comes after an update, and after a check without an answer', async () => {
    await wait(FIT, () => ({ current: '0.1.5', latest: '0.1.6', url: 'u', installable: true }));
    expect(card()).toBeNull();
    await act(async () => app.store.set({ update: null }));
    expect(card()).not.toBeNull();
    host.dispose();
    host = createHost();
    vi.useFakeTimers();
    fake.handlers.check_for_updates = () => new Promise(() => {});
    await show();
    await act(async () => { void app.start(); app.watchForUpdates(); await vi.advanceTimersByTimeAsync(9000); });
    expect(card()).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
    expect(card()).not.toBeNull();
  });

  it('is not offered without its program', async () => {
    await wait({ ...FIT, installed: false, offer: false });
    expect(card()).toBeNull();
    expect(app.notices.store.get().items).toEqual([]);
    await act(async () => app.store.set({ settingsTab: 'general' }));
    await settle();
    expect(document.body.textContent).not.toContain('Changing it restarts GitGud');
  });

  it('is not tried while git works, and nothing is chosen then', async () => {
    await wait();
    await open('/src/alpha');
    const fetched = deferred<unknown>();
    fake.handlers.fetch_remote = () => fetched.promise;
    await act(async () => { void app.commands.fetch('/src/alpha'); });
    await click(button('Try it'));
    await settle();
    expect(card()!.textContent).toContain('Git is still working');
    expect(fake.calls('switch_interface')).toEqual([]);
    await act(async () => fetched.resolve(done));
    await settle();
    // The backend knows of more than the page does.
    for (const [error, text] of [['busy: sign-in', 'sign-in'], ['busy: request', 'being sent'], ['busy: git', 'Git is still working'], ['busy: switch', 'already being changed'], ['interface: unsavedText', 'cannot be saved']]) {
      fake.handlers.switch_interface = () => { throw error; };
      await click(button('Try it'));
      await settle();
      expect(card()!.querySelector('[role="alert"]')!.textContent).toContain(text);
    }
    expect(fake.calls('answer_offer')).toEqual([]);
  });

  it('gets the tabs as they are, and nobody can change anything meanwhile', async () => {
    await wait();
    const saved = deferred<void>(), store = fake.handlers.set_session, going = deferred<void>();
    fake.handlers.set_session = async args => { await saved.promise; return store(args); };
    fake.handlers.switch_interface = () => going.promise;
    await open('/src/alpha');
    await click(button('Try it'));
    expect($('[role="dialog"]').textContent).toBe('Opening the other interface…');
    expect($('.gg-modal-overlay').contains(document.activeElement)).toBe(true);
    expect(fake.calls('switch_interface')).toEqual([]);
    await act(async () => saved.resolve());
    await settle();
    expect(fake.calls('switch_interface')).toEqual([{ to: 'native' }]);
    expect(fake.state.sessions.default.tabs.map((tab: { path: string }) => tab.path)).toEqual(['/src/alpha']);
    await act(async () => going.resolve());
    expect($('[role="dialog"]'), 'GitGud ends now').not.toBeNull();
  });

  it('asks before it ends a program in a terminal, and "no" leaves everything as it is', async () => {
    await wait();
    fake.handlers.terminals_at_work = () => true;
    fake.handlers.switch_interface = () => new Promise(() => {});
    await click(button('Try it'));
    await settle();
    expect(document.querySelector('[role="dialog"]')!.textContent).toContain('A program is still running in a terminal');
    await click($('.gg-modal-card .btn-ghost'));
    await settle();
    expect(card()).not.toBeNull();
    expect(app.interfaces.store.get().changing).toBe(false);
    expect(fake.calls('switch_interface')).toEqual([]);
    await click(button('Try it'));
    await settle();
    await click($('.gg-modal-card .btn-primary'));
    await settle();
    expect(fake.calls('switch_interface')).toEqual([{ to: 'native' }]);
  });

  it('asks before it loses what was typed into a file in conflict', async () => {
    await wait();
    fake.state.conflicts = [{ xy: 'UU', path: 'x.ts', worktree: 'x', binary: false, has_markers: true, has_base: true, has_ours: true, has_theirs: true }];
    fake.handlers.switch_interface = () => { throw 'busy: git'; };
    await open('/src/alpha');
    await click([...document.querySelectorAll('.conflict-actions button')].find(node => node.textContent === 'Edit')!);
    const field = $<HTMLTextAreaElement>('#conflict-edit-input');
    const answer = async (name: string) => { await click([...document.querySelectorAll('.gg-modal-card button')].find(node => node.textContent === name)!); await settle(); };
    await type(field, 'solved');
    await click(button('Try it'));
    await settle();
    expect($('.gg-modal-card').textContent).toContain('x.ts');
    await answer('Cancel');
    expect(fake.calls('switch_interface')).toEqual([]);
    await click(button('Try it'));
    await settle();
    await answer('Close and lose it');
    expect(fake.calls('switch_interface')).toEqual([{ to: 'native' }]);
    expect($<HTMLTextAreaElement>('#conflict-edit-input').value, 'it did not change after all').toBe('solved');
    // As it was read there is nothing to lose.
    await type(field, 'x');
    await click(button('Try it'));
    await settle();
    expect(fake.calls('switch_interface')).toHaveLength(2);
  });

  it('takes no key from the moment it is tried until it is refused', async () => {
    await wait();
    await open('/src/alpha');
    const field = $<HTMLInputElement>('#commit-summary');
    const saved = deferred<void>(), store = fake.handlers.set_session;
    await type(field, 'Half a mess');
    field.focus();
    fake.handlers.set_session = async args => { await saved.promise; return store(args); };
    fake.handlers.switch_interface = () => { throw 'busy: git'; };
    // Without the dialog, which only comes with the next picture.
    let changing!: Promise<void>;
    act(() => {
      changing = app.interfaces.change('native');
      expect(document.activeElement).toBe(document.body);
      const key = () => new KeyboardEvent('keydown', { key: 'Enter', ctrlKey: true, bubbles: true, cancelable: true });
      expect(field.dispatchEvent(key())).toBe(false);
      expect(window.dispatchEvent(key())).toBe(false);
    });
    await settle();
    expect(fake.calls('commit')).toEqual([]);
    await act(async () => { saved.resolve(); await changing; });
    await settle();
    expect($('[role="dialog"]')).toBeNull();
    expect(document.activeElement).toBe(field);
    expect(field.value).toBe('Half a mess');
    expect(field.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true }))).toBe(true);
  });

  it('says why it did not come up, and stays offered', async () => {
    await wait();
    fake.handlers.switch_interface = () => { throw 'interface: failed: nothing can be drawn'; };
    fake.handlers.interface_state = () => ({ ...FIT, failure: 'nothing can be drawn', offer: false });
    await click(button('Try it'));
    await settle();
    expect(card()!.querySelector('[role="alert"]')!.textContent).toBe('The native interface did not start on this PC: nothing can be drawn');
    expect($('[role="dialog"]')).toBeNull();
    expect(button('Try it').disabled).toBe(false);
  });

  it('is behind the bell once, also after an answer', async () => {
    await wait();
    await click(button('No thanks'));
    await bell();
    await click($('.notice.native .notice-body'));
    await settle();
    expect(card()).not.toBeNull();
    await click(button('No thanks'));
    act(() => app.notices.clear());
    await act(() => app.interfaces.offer());
    expect(app.notices.store.get().items, 'deleted is deleted').toEqual([]);
  });

  it('is told about at the start when it was chosen and another one opened', async () => {
    fake.handlers.interface_state = () => ({ ...FIT, chosen: 'native', failure: 'it did not answer in time', offer: false });
    await boot();
    expect($('.toast-msg').textContent).toBe('The native interface did not start on this PC: it did not answer in time');
    expect(app.notices.store.get().items[0]).toMatchObject({ kind: 'error', read: false });
    await act(async () => app.store.set({ settingsTab: 'general' }));
    await settle();
    const select = [...document.querySelectorAll('select')].find(node => [...node.options].some(({ value }) => value === 'native'))!;
    expect(select.value).toBe('native');
    // Back to web: that is what runs, so nothing has to end.
    fake.handlers.switch_interface = () => { fake.handlers.interface_state = () => ({ ...FIT, offer: false }); };
    await type(select, 'web');
    await settle();
    expect($('[role="dialog"]')).toBeNull();
    expect(fake.calls('switch_interface')).toEqual([{ to: 'web' }]);
    expect(select.value).toBe('web');
  });

  it('can be chosen in the settings, which ask first', async () => {
    fake.handlers.interface_state = () => ({ ...FIT, offer: false });
    await boot();
    await act(async () => app.store.set({ settingsTab: 'general' }));
    await settle();
    const select = [...document.querySelectorAll('select')].find(node => [...node.options].some(({ value }) => value === 'native'))!;
    await type(select, 'native');
    await click([...document.querySelectorAll('[role="dialog"] button')].find(node => node.textContent === 'Cancel')!);
    await settle();
    expect(fake.calls('switch_interface')).toEqual([]);
    expect(select.value).toBe('web');
    fake.handlers.switch_interface = () => { throw 'busy: git'; };
    await type(select, 'native');
    expect($('[role="dialog"]').textContent).toContain('Terminals are closed');
    await click([...document.querySelectorAll('[role="dialog"] button')].find(node => node.textContent === 'Restart')!);
    await settle();
    expect(fake.calls('switch_interface')).toEqual([{ to: 'native' }]);
    expect($('.toast-msg').textContent).toContain('Git is still working');
  });

  it('leaves notices alone that this version does not know', async () => {
    const known = { kind: 'error', text: 'e', id: 'error:e', at: 1, read: true };
    fake.state.remembered.values['gg.notices.default'] = [{ kind: 'later', id: 'later', at: 2, read: false }, known];
    await boot();
    await bell();
    expect(app.notices.store.get().items).toEqual([known]);
  });

  it('tells once about what could not be saved at the end', async () => {
    fake.state.remembered.values['gg.unsaved'] = true;
    await boot();
    expect($('.toast-msg').textContent).toContain('could not save the last changes');
    expect(fake.state.remembered.values).not.toHaveProperty(['gg.unsaved']);
  });
});
