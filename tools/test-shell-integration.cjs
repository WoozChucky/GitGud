// Boots the real index.html with the built bundle and a fake backend. Vitest
// covers behaviour from source; this covers what only the build can break: the
// page, script order, the splash screen, and the bundled styles.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const { JSDOM, VirtualConsole } = require('jsdom');
const read = file => fs.readFileSync('app/frontend/' + file, 'utf8');

const problems = [];
const virtualConsole = new VirtualConsole();
virtualConsole.on('jsdomError', error => problems.push(error.message));
for (const level of ['error', 'warn']) virtualConsole.on(level, (...args) => problems.push(args.join(' ')));
const page = read('index.html');
const sources = [...page.matchAll(/<(?:script[^>]*src|link[^>]*href)="([^"]+)"/g)].map(match => match[1]);
const dom = new JSDOM(page.replace(/<script[^>]*src[^>]*><\/script>/g, '').replace(/<link[^>]*>/g, ''),
  { runScripts: 'outside-only', url: 'http://localhost/', pretendToBeVisual: true, virtualConsole });
const { window } = dom;
const { document } = window;

const oid = '1'.repeat(40);
const lists = ['list_recent', 'repo_submodules', 'prompt_pending', 'rebase_todo_pending', 'editor_pending'];
const status = { head_oid: oid, branch: 'main', upstream: null, ahead: 0, behind: 0, entries: [{ Untracked: { path: 'new.txt' } }] };
const backend = {
  ...Object.fromEntries(lists.map(name => [name, () => []])),
  list_profiles: () => ({ active: 'default', profiles: [{ id: 'default', name: 'Default', color: '#45c4b0', git_name: '', git_email: '' }] }),
  get_settings: () => ({ ui: { locale: 'en', display: { author_date: 'relative', graph_avatars: false }, confirm: {}, tools: {}, editor_profiles: [], sync: { minutes: 0 }, notify: { commits: true, pulls: true, issues: true } }, session: { tabs: [{ path: '/src/a', alias: null }], active: '/src/a' } }),
  list_repos: () => [{ path: '/src/b', name: 'b' }], list_favorites: () => ['/src/b'],
  open_repo: ({ path }) => ({ path, report: null }), take_pending_open: () => [], take_damaged_settings: () => [],
  terminals_at_work: () => false,
  interface_state: () => ({ running: 'web', chosen: 'web', installed: false, paused: false, failure: null, offer: false }),
  ui_state_all: () => ({ version: 1, imported: true, values: {} }), ui_state_set: () => null, about: () => ({ version: '0.1.0', system: 'Windows 11' }),
  repo_graph: () => ({ head_branch: 'main', head_oid: oid, edges: [], rows: [{ oid, lane: 0, parents: [], subject: 'First', author_name: 'n', author_email: 'e', author_time: 1, refs: [], is_head: true }] }),
  repo_files: () => ({ status, conflicts: [] }),
  repo_overview: () => ({
    status, branches: [{ name: 'main', oid, upstream: null, ahead: 0, behind: 0, is_current: true, subject: 's' }], conflicts: [],
    rebase: { in_progress: false }, cherry_pick: { in_progress: false }, complete: true,
  }),
  repo_lists: () => ({ remotes: [], remote_branches: [], tags: [], stashes: [], worktrees: [], complete: true }),
  jira_token_status: () => false, trello_token_status: () => false, set_session: () => null,
  integrations_status: () => ({ provider: 'github', repo: { owner: 'o', name: 'a' }, has_token: false }),
};
window.__TAURI__ = {
  core: { invoke: async (name, args = {}) => {
    if (!backend[name]) { problems.push('unexpected command ' + name); throw 'unexpected ' + name; }
    return backend[name](args);
  } },
  event: { listen: async () => () => {} },
};
window.ResizeObserver = class { observe() {} disconnect() {} };
window.HTMLCanvasElement.prototype.getContext = () => new Proxy({}, { get: () => () => ({}), set: () => true });
window.Element.prototype.scrollIntoView = () => {};

const settle = () => new Promise(resolve => setTimeout(resolve, 80));
const texts = selector => [...document.querySelectorAll(selector)].map(node => node.textContent);

(async () => {
  for (const file of sources) assert.ok(fs.existsSync('app/frontend/' + file), 'index.html names a missing file: ' + file);
  assert.ok(document.getElementById('splash'), 'the splash covers the window until the app is ready');
  new vm.Script(read('generated/gitgud-ui.js'), { filename: 'gitgud-ui.js' }).runInContext(dom.getInternalVMContext());
  await settle();
  assert.equal(document.getElementById('splash'), null);
  assert.deepEqual(texts('.repo-tab-name'), ['a']);
  assert.deepEqual(texts('.graph-subject').slice(-1), ['First']);
  assert.deepEqual(texts('.change-name'), ['new.txt']);
  document.querySelector('.home-tab').click();
  await settle();
  assert.deepEqual(texts('.repo-item-name'), ['b']);
  assert.match(read('generated/gitgud-ui.css'), /#topbar/);
  const ids = [...document.querySelectorAll('[id]')].map(node => node.id);
  assert.deepEqual(ids.filter((id, index) => ids.indexOf(id) !== index), [], 'duplicate element ids');
  assert.deepEqual(problems, [], 'errors or warnings while running');
  console.log('Page boot, restored session and home: PASS');
  process.exit(0);
})().catch(error => { console.error(error); console.error(problems); process.exit(1); });
