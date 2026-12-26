import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fakeBackend } from './fake-backend';
import { uiState } from './ui-state';

let fake: ReturnType<typeof fakeBackend>;
beforeEach(() => {
  localStorage.clear();
  fake = fakeBackend();
});

const path = 'C:\\src\\my.app';
/** Every key, as versions up to 0.1.4 wrote it, and as it is in the file. */
const KEYS: Array<[string, string, unknown]> = [
  ['gg.update.told', '0.1.4', '0.1.4'],
  ['gg.news.work', '{"/a":{"pulls":7}}', { '/a': { pulls: 7 } }],
  ['gg.notices.work', '[{"kind":"error","text":"x","id":"error:x","at":1,"read":true}]', [{ kind: 'error', text: 'x', id: 'error:x', at: 1, read: true }]],
  ['gg.hiddenBranches.' + path, '["a","b"]', ['a', 'b']],
  ['gg.rpView.' + path, 'tree', 'tree'],
  ['gg.sections', '["tags"]', ['tags']],
  ['gg.sections.' + path, '[]', []],
  ['gg.folders.' + path, '["src"]', ['src']],
  ['gg.split.l', '260', 260],
  ['gg.split.r', '420.5', 420.5],
  ['gg.split.changes', '50', 50],
  ['gg.terminal.height', '300', 300],
  ['gg.graph.columns', '{"ref":100,"band":90}', { ref: 100, band: 90 }],
  ['gg.diff.sideBySide', '1', 1],
  ['gg.clone.source', 'github', 'github'],
  // Digits only, and too many for a number.
  ['gitgud.trello.board', '612345678901234567890123', '612345678901234567890123'],
];
const values = Object.fromEntries(KEYS.map(([key, , value]) => [key, value]));

describe('what is remembered between starts', () => {
  it('takes over every key of earlier versions, once', async () => {
    for (const [key, text] of KEYS) localStorage.setItem(key, text);
    localStorage.setItem('gg.split.broken', '{');
    localStorage.setItem('somebody.else', '1');
    await uiState.load(fake.backend);
    expect(fake.state.remembered).toEqual({ version: 1, imported: true, values });
    for (const [key, , value] of KEYS) expect(uiState.get(key)).toEqual(value);

    localStorage.setItem('gg.split.l', '300');
    await uiState.load(fake.backend);
    expect(fake.calls('ui_state_import')).toHaveLength(1);
    expect(uiState.get('gg.split.l')).toBe(260);
  });

  it('writes to the file, and to localStorage the way 0.1.4 reads it', async () => {
    await uiState.load(fake.backend);
    for (const [key, text, value] of KEYS) {
      uiState.set(key, value);
      expect([uiState.get(key), localStorage.getItem(key)]).toEqual([value, text]);
    }
    expect(fake.state.remembered.values).toEqual(values);
    uiState.set('gg.graph.columns', null);
    expect([uiState.get('gg.graph.columns'), localStorage.getItem('gg.graph.columns')]).toEqual([null, null]);
    expect(fake.state.remembered.values).not.toHaveProperty(['gg.graph.columns']);
  });

  it('leaves what another interface changed where 0.1.4 finds it', async () => {
    localStorage.setItem('gg.split.l', '200');
    fake.state.remembered = { version: 1, imported: true, values: { 'gg.split.l': 300, 'gg.rpView./a': 'tree', 'gg.draft./a': { summary: 'x' } } };
    await uiState.load(fake.backend);
    expect({ ...localStorage }).toEqual({ 'gg.split.l': '300', 'gg.rpView./a': 'tree' });
  });

  it('keeps drafts out of localStorage', async () => {
    await uiState.load(fake.backend);
    uiState.set('gg.draft./a', { summary: 'secret' });
    uiState.set('gg.pull-draft./a.main', { title: 'secret' });
    expect(localStorage).toHaveLength(0);
    expect(uiState.entries('gg.draft.')).toEqual([['/a', { summary: 'secret' }]]);
    expect(Object.keys(fake.state.remembered.values)).toEqual(['gg.draft./a', 'gg.pull-draft./a.main']);
  });

  it('has the layout of localStorage when the backend fails', async () => {
    localStorage.setItem('gg.split.l', '300');
    fake.handlers.ui_state_all = () => { throw 'broken'; };
    await uiState.load(fake.backend);
    expect(uiState.get('gg.split.l')).toBe(300);
    fake.handlers.ui_state_set = () => { throw 'broken'; };
    uiState.set('gg.split.l', 310);
    expect([uiState.get('gg.split.l'), localStorage.getItem('gg.split.l')]).toEqual([310, '310']);
  });

  it('has the layout of localStorage when the backend does not answer', async () => {
    localStorage.setItem('gg.split.l', '300');
    fake.handlers.ui_state_all = () => new Promise(() => {});
    vi.useFakeTimers();
    try {
      let loaded = false;
      void uiState.load(fake.backend).then(() => { loaded = true; });
      await vi.advanceTimersByTimeAsync(5000);
      expect(loaded).toBe(false); // a busy computer is no reason to hide drafts
      await vi.advanceTimersByTimeAsync(4000); // before main.tsx uncovers the window
      expect([loaded, uiState.get('gg.split.l')]).toEqual([true, 300]);
    } finally { vi.useRealTimers(); }
  });

  it('does without localStorage', async () => {
    fake.state.remembered.values = { 'gg.split.l': 300 };
    vi.stubGlobal('localStorage', new Proxy({}, { get: () => { throw new Error('denied'); }, ownKeys: () => { throw new Error('denied'); } }));
    try {
      await uiState.load(fake.backend);
      uiState.set('gg.split.r', 400);
      expect([uiState.get('gg.split.l'), uiState.get('gg.split.r')]).toEqual([300, 400]);
    } finally { vi.unstubAllGlobals(); }
    // An import happens once: what could not be read now is taken over later.
    expect([fake.calls('ui_state_import'), fake.state.remembered.imported]).toEqual([[], false]);
    localStorage.setItem('gg.split.changes', '50');
    await uiState.load(fake.backend);
    expect([fake.state.remembered.imported, uiState.get('gg.split.changes'), uiState.get('gg.split.r')]).toEqual([true, 50, 400]);
  });

  it('is the only place that touches localStorage', () => {
    const files = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });
    const users = Object.entries(files).filter(([file, text]) => !/\.test\./.test(file) && text.includes('localStorage.'));
    expect(users.map(([file]) => file)).toEqual(['./ui-state.ts']);
  });
});
