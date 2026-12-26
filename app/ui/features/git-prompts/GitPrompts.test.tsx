import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { $, click, createHost, deferred, press, settle, t, texts, type } from '../../test-utils';
import { openForm } from '../overlays/overlays';
import { GitPrompts } from './GitPrompts';
import type { GitPromptBridge } from './useSessionQueue';

let host: ReturnType<typeof createHost>;
let events: Record<string, Array<(event: { payload: any }) => void>>;
let invoke: ReturnType<typeof vi.fn<(command: string, args?: Record<string, unknown>) => Promise<any>>>;
let onError: ReturnType<typeof vi.fn<(message: string) => void>>;
const emit = (event: string, payload: unknown) => act(async () => events[event]?.forEach(handler => handler({ payload })));
const answers = () => invoke.mock.calls.filter(([command]) => !command.endsWith('_pending'));

async function render() {
  const bridge = {
    invoke, onError,
    listen: async (event: string, handler: any) => { (events[event] ??= []).push(handler); return () => {}; },
  } as unknown as GitPromptBridge;
  act(() => mount(host.host, <GitPrompts bridge={bridge} t={t}/>));
  await settle();
}
beforeEach(() => {
  host = createHost();
  events = {};
  invoke = vi.fn(async command => command.endsWith('_pending') ? [] : undefined);
  onError = vi.fn();
});
afterEach(() => host.dispose());

describe('credential prompts', () => {
  it('asks one at a time, including prompts pending from startup', async () => {
    invoke.mockImplementation(async command => command === 'prompt_pending' ? [{ session_id: 'a', kind: 'u', url_or_key: 'https://x' }] : command.endsWith('_pending') ? [] : undefined);
    await render();
    await emit('gud://prompt', { session_id: 'b', kind: 'pw', url_or_key: null });
    expect($<HTMLInputElement>('#prompt-input').type).toBe('text');
    await type($<HTMLInputElement>('#prompt-input'), 'me');
    await click($('#prompt-remember'));
    await press($('#prompt-input'), 'Enter');
    expect(answers()).toEqual([['prompt_answer', { sessionId: 'a', value: 'me', remember: false }]]);
    expect($<HTMLInputElement>('#prompt-input').type).toBe('password');
    expect($<HTMLInputElement>('#prompt-input').value).toBe('');
    await press($('#prompt-input'), 'Escape');
    expect(answers()[1]).toEqual(['prompt_cancel', { sessionId: 'b' }]);
    expect($('#prompt-overlay')).toBeNull();
  });

  it('offers to remember only what belongs to an address or a key', async () => {
    await render();
    await emit('gud://prompt', { session_id: 'a', kind: 'p', url_or_key: null });
    expect($('#prompt-remember')).toBeNull();
    await press($('#prompt-input'), 'Enter');
    expect(answers()).toEqual([['prompt_answer', { sessionId: 'a', value: '', remember: false }]]);
    await emit('gud://prompt', { session_id: 'b', kind: 'p', url_or_key: 'C:/keys/id' });
    expect($<HTMLInputElement>('#prompt-remember').checked).toBe(true);
  });

  it('does not answer the next prompt on a double click', async () => {
    const pending = deferred<void>();
    invoke.mockImplementation(command => command.endsWith('_pending') ? Promise.resolve([]) : pending.promise);
    await render();
    await emit('gud://prompt', { session_id: 'a', kind: 'pw', url_or_key: null });
    await emit('gud://prompt', { session_id: 'b', kind: 'pw', url_or_key: null });
    await press($('#prompt-input'), 'Enter');
    await press($('#prompt-input'), 'Enter');
    expect(answers()).toHaveLength(1);
    await act(async () => pending.resolve());
    expect($('#prompt-overlay')).not.toBeNull();
  });

  it('moves on when the backend already dropped the prompt', async () => {
    invoke.mockImplementation(command => command.endsWith('_pending') ? Promise.resolve([]) : Promise.reject('timed out'));
    await render();
    await emit('gud://prompt', { session_id: 'a', kind: 'p', url_or_key: null });
    await click($('#prompt-cancel'));
    expect(onError).toHaveBeenCalledWith('timed out');
    expect($('#prompt-overlay')).toBeNull();
  });
});

describe('a prompt nobody can answer any more', () => {
  const gone = (session_id: string) => emit('gud://prompt-gone', { session_id });
  const password = (session_id: string) => ({ session_id, kind: 'pw', url_or_key: null });

  it.each([
    ['gud://prompt', password('a'), '#prompt-overlay'],
    ['gud://rebase-todo', { session_id: 'a', lines: [] }, '#rebase-overlay'],
    ['gud://editor-message', { session_id: 'a', content: 'subject' }, '#editor-overlay'],
  ])('closes with a notice: %s', async (event, payload, overlay) => {
    await render();
    await emit(event, payload);
    await gone('b');
    expect($(overlay)).not.toBeNull();
    expect(onError).not.toHaveBeenCalled();
    await gone('a');
    expect($(overlay)).toBeNull();
    expect(onError.mock.calls).toEqual([['prompts.gone']]);
    expect(answers()).toEqual([]);
  });

  it('gives its place to the next one, and is not missed in the line behind it', async () => {
    await render();
    for (const id of ['a', 'b', 'c']) await emit('gud://prompt', password(id));
    await type($<HTMLInputElement>('#prompt-input'), 'for a');
    await gone('b');
    expect(onError).not.toHaveBeenCalled();
    expect($<HTMLInputElement>('#prompt-input').value).toBe('for a');
    await gone('a');
    expect($<HTMLInputElement>('#prompt-input').value).toBe('');
    await press($('#prompt-input'), 'Enter');
    expect(answers()).toEqual([['prompt_answer', { sessionId: 'c', value: '', remember: false }]]);
  });

  it('is told once when it goes while its answer is on the way', async () => {
    const pending = deferred<void>();
    invoke.mockImplementation(command => command.endsWith('_pending') ? Promise.resolve([]) : pending.promise);
    await render();
    await emit('gud://prompt', password('a'));
    await press($('#prompt-input'), 'Enter');
    await gone('a');
    await act(async () => pending.reject('no pending prompt for session a'));
    expect(onError.mock.calls).toEqual([['prompts.gone']]);
    // The same session can ask again, and what goes wrong then is said.
    invoke.mockRejectedValue('no connection');
    await emit('gud://prompt', password('a'));
    await press($('#prompt-input'), 'Enter');
    expect(onError.mock.calls).toEqual([['prompts.gone'], ['no connection']]);
  });

  it('keeps a message somebody was writing, to be copied', async () => {
    const copied = vi.fn(async () => {});
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: copied } });
    await render();
    for (const id of ['a', 'b']) {
      await emit('gud://editor-message', { session_id: id, content: 'subject' });
      await type($<HTMLTextAreaElement>('#editor-input'), 'long text for ' + id);
      await gone(id);
      expect($('#editor-overlay')).toBeNull();
    }
    // Another one to edit comes on top, and is not mistaken for a kept one.
    await emit('gud://editor-message', { session_id: 'c', content: 'subject' });
    expect($('#editor-overlay').contains(document.activeElement)).toBe(true);
    await gone('c');
    expect(onError).toHaveBeenCalledTimes(3);

    expect($<HTMLTextAreaElement>('#unsent-text').value).toBe('long text for a');
    expect($('#unsent-overlay').contains(document.activeElement)).toBe(true);
    await press($('#unsent-text'), 'Escape'); // would lose it
    await click($('#unsent-copy'));
    expect(copied.mock.calls).toEqual([['long text for a']]);
    expect($('#unsent-copy').textContent).toBe('toasts.copied');
    await click($('#unsent-close'));
    expect($<HTMLTextAreaElement>('#unsent-text').value).toBe('long text for b');
    expect($('#unsent-copy').textContent).toBe('menu.copy');
    await click($('#unsent-close'));
    expect($('#unsent-overlay')).toBeNull();
    expect(answers()).toEqual([]);
    Reflect.deleteProperty(navigator, 'clipboard');
  });

  it('keeps nothing of a message that was sent, cancelled or not touched', async () => {
    await render();
    for (const button of ['#editor-apply', '#editor-cancel']) {
      await emit('gud://editor-message', { session_id: 'a', content: 'subject' });
      await type($<HTMLTextAreaElement>('#editor-input'), 'edited');
      await click($(button));
      await emit('gud://editor-message', { session_id: 'b', content: 'subject' });
      await gone('b');
    }
    expect(onError).toHaveBeenCalledTimes(2);
    invoke.mockRejectedValue('no pending message edit for session c');
    await emit('gud://editor-message', { session_id: 'c', content: 'subject' });
    await type($<HTMLTextAreaElement>('#editor-input'), 'edited');
    await click($('#editor-cancel'));
    expect($('#unsent-overlay')).toBeNull();
  });

  it('keeps a message that was sent too late', async () => {
    invoke.mockImplementation(command => command.endsWith('_pending') ? Promise.resolve([]) : Promise.reject('no pending message edit for session a'));
    await render();
    await emit('gud://editor-message', { session_id: 'a', content: 'subject' });
    await type($<HTMLTextAreaElement>('#editor-input'), 'edited');
    await click($('#editor-apply'));
    expect($<HTMLTextAreaElement>('#unsent-text').value).toBe('edited');
  });

  it('says so in words when the answer is refused first', async () => {
    invoke.mockImplementation(command => command.endsWith('_pending') ? Promise.resolve([]) : Promise.reject('no pending prompt for session a'));
    await render();
    await emit('gud://prompt', password('a'));
    await press($('#prompt-input'), 'Enter');
    await gone('a');
    expect(onError.mock.calls).toEqual([['prompts.gone']]);
  });

  it('does not come back with the list of open ones', async () => {
    const pending = deferred<unknown[]>();
    invoke.mockImplementation(command => command === 'prompt_pending' ? pending.promise : Promise.resolve([]));
    await render();
    await gone('a');
    await act(async () => pending.resolve([password('a'), password('b')]));
    await press($('#prompt-input'), 'Enter');
    expect(answers()).toEqual([['prompt_answer', { sessionId: 'b', value: '', remember: false }]]);
    expect($('#prompt-overlay')).toBeNull();
  });
});

describe('prompts and other dialogs', () => {
  const password = { session_id: 'a', kind: 'pw', url_or_key: null };
  const field = () => $<HTMLInputElement>('input[name="name"]');
  const card = () => field().closest<HTMLElement>('.gg-modal-overlay')!;
  const dialogs = () => [...document.querySelectorAll('[aria-modal="true"]')].map(dialog => dialog.id || 'form');
  const form = (submit = async (): Promise<string | null> => null) => act(async () => {
    void openForm({ title: 'New remote', confirmLabel: 'Add', fields: [{ name: 'name', label: 'Name' }], submit }, t);
  });
  afterEach(async () => { if (field()) await press(field(), 'Escape'); });

  it('a password prompt covers an open form', async () => {
    await render();
    await form();
    expect(document.activeElement).toBe(field());
    await emit('gud://prompt', password);
    expect(dialogs()).toEqual(['form', 'prompt-modal']);
    expect(document.activeElement).toBe($('#prompt-input'));
    await press($('#prompt-input'), 'Enter');
    expect(dialogs()).toEqual(['form']);
    expect(document.activeElement).toBe(field());
  });

  it('a form that opens under a password prompt gets the focus only afterwards', async () => {
    await render();
    await emit('gud://prompt', password);
    await form();
    expect(document.activeElement).toBe($('#prompt-input'));
    await press($('#prompt-input'), 'Enter');
    expect(card().contains(document.activeElement)).toBe(true);
  });

  it('a form that closes under a password prompt does not take the focus along', async () => {
    const button = document.body.appendChild(document.createElement('button'));
    button.focus();
    await render();
    await form();
    await emit('gud://prompt', password);
    await press(field(), 'Escape');
    expect(document.activeElement).toBe($('#prompt-input'));
    button.remove();
  });

  it('the focus returns to the form after a user name and a password', async () => {
    await render();
    await form();
    await emit('gud://prompt', { ...password, kind: 'u' });
    await emit('gud://prompt', password);
    expect(document.activeElement).toBe($('#prompt-input'));
    await press($('#prompt-input'), 'Enter');
    expect(document.activeElement).toBe(field());
  });

  it('a form that waits for git still has the keyboard after the answer', async () => {
    await render();
    await form(() => new Promise(() => {}));
    await type(field(), 'origin');
    await click(card().querySelector('[type="submit"]')!);
    act(() => (document.activeElement as HTMLElement).blur()); // as the browser does with a disabled button
    await emit('gud://prompt', password);
    await press($('#prompt-input'), 'Enter');
    expect(card().contains(document.activeElement)).toBe(true);
  });

  it('a message to edit stays under a password prompt', async () => {
    await render();
    await emit('gud://prompt', password);
    await emit('gud://editor-message', { session_id: 'm', content: 'subject' });
    expect(dialogs()).toEqual(['editor-modal', 'prompt-modal']);
    expect(document.activeElement).toBe($('#prompt-input'));
    await press($('#prompt-input'), 'Enter');
    expect($('#editor-overlay').contains(document.activeElement)).toBe(true);
  });
});

describe('rebase todo editor', () => {
  const line = (subject: string, editable = true) => ({ action: editable ? 'pick' : 'other', commit: editable ? 'abc' : null, subject, editable, raw: subject });

  it('submits the permutation and keeps static lines verbatim', async () => {
    await render();
    await emit('gud://rebase-todo', { session_id: 'r', lines: [line('one'), line('two'), line('# note', false)] });
    await type($<HTMLSelectElement>('.todo-action'), 'squash');
    await click(document.querySelectorAll('.todo-move')[1]);
    expect(texts('.todo-desc')).toEqual(['abc two', 'abc one', '# note']);
    await click($('#rebase-apply'));
    expect(answers()).toEqual([['rebase_todo_apply', { sessionId: 'r', order: [1, 0, 2], actions: ['pick', 'squash', ''] }]]);
  });

  it('restarts from the new payload when the visible session is replaced', async () => {
    await render();
    await emit('gud://rebase-todo', { session_id: 'r', lines: [line('old')] });
    await emit('gud://rebase-todo', { session_id: 'r', lines: [line('new a'), line('new b')] });
    expect(texts('.todo-desc')).toEqual(['abc new a', 'abc new b']);
    await click($('#rebase-apply'));
    expect(answers()[0][1]).toEqual({ sessionId: 'r', order: [0, 1], actions: ['pick', 'pick'] });
    expect($('#rebase-overlay')).toBeNull();
  });
});

describe('message editor', () => {
  it('treats Enter as a newline and applies the text verbatim on Ctrl+Enter', async () => {
    await render();
    await emit('gud://editor-message', { session_id: 'm', content: 'subject\n\n# comment\n' });
    await press($('#editor-input'), 'Enter');
    expect(answers()).toHaveLength(0);
    await type($<HTMLTextAreaElement>('#editor-input'), 'edited \n');
    await press($('#editor-input'), 'Enter', { ctrlKey: true });
    expect(answers()).toEqual([['editor_apply', { sessionId: 'm', content: 'edited \n' }]]);
  });
});
