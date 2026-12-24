import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { $, click, createHost, deferred, press, settle, t, texts, type } from '../../test-utils';
import { openForm } from '../overlays/overlays';
import { GitPrompts } from './GitPrompts';
import type { GitPromptBridge } from './useSessionQueue';

let host: ReturnType<typeof createHost>;
let events: Record<string, (event: { payload: any }) => void>;
let invoke: ReturnType<typeof vi.fn<(command: string, args?: Record<string, unknown>) => Promise<any>>>;
let onError: ReturnType<typeof vi.fn<(message: string) => void>>;
const emit = (event: string, payload: unknown) => act(async () => events[event]({ payload }));
const answers = () => invoke.mock.calls.filter(([command]) => !command.endsWith('_pending'));

async function render() {
  const bridge = {
    invoke, onError,
    listen: async (event: string, handler: any) => { events[event] = handler; return () => {}; },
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
