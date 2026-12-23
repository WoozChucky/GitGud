import { act, useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { $, click, createHost, press, settle, t, type } from '../../test-utils';
import { EMPTY_DRAFT, joinMessage, splitMessage, type CommitDraft } from '../../app/drafts';
import { CommitComposer, type CommitComposerProps } from './CommitComposer';

let host: ReturnType<typeof createHost>;
let props: Omit<CommitComposerProps, 'draft' | 'onDraft'>;
let draft: CommitDraft;

function Harness({ start }: { start: CommitDraft }) {
  const [value, setValue] = useState(start);
  draft = value;
  return <CommitComposer {...props} draft={value} onDraft={change => setValue(before => ({ ...before, ...change }))}/>;
}
beforeEach(() => {
  host = createHost();
  props = {
    t, staged: 1, unstaged: 0, onCommit: vi.fn(async () => true), onStageAll: vi.fn(async () => true),
    ai: 'openai', writing: false, canUndo: false, onWrite: vi.fn(), onStopWriting: vi.fn(), onUndoWriting: vi.fn(), onSetUpAi: vi.fn(),
    onLoadHead: vi.fn(async () => 'Previous subject\n\nPrevious body'),
  };
});
afterEach(() => host.dispose());
const render = (start = EMPTY_DRAFT) => act(() => mount(host.host, <Harness start={start}/>));
const summary = () => $<HTMLInputElement>('#commit-summary');
const write = () => $<HTMLButtonElement>('#commit-head button:last-child');
const commit = () => $<HTMLButtonElement>('#btn-commit');
const option = (index: number) => document.querySelectorAll<HTMLInputElement>('#commit-options input')[index];

describe('commit composer', () => {
  it('commits on Ctrl+Enter', async () => {
    render();
    expect(commit().disabled).toBe(true);
    await type(summary(), 'x'.repeat(73));
    expect($('#commit-counter').className).toBe('over');
    await type($<HTMLTextAreaElement>('#commit-description'), 'Details');
    await click(option(1));
    await press($('#commit-description'), 'Enter', { ctrlKey: true });
    expect(props.onCommit).toHaveBeenCalledOnce();
    expect(draft.signOff).toBe(true);
  });

  it('keeps the draft when the commit fails', async () => {
    vi.mocked(props.onCommit).mockResolvedValue(false);
    render({ ...EMPTY_DRAFT, summary: 'Keep this' });
    await click(commit());
    expect(summary().value).toBe('Keep this');
  });

  it('stages everything first when nothing is staged, and stops if that fails', async () => {
    props = { ...props, staged: 0, unstaged: 3, onStageAll: vi.fn(async () => false) };
    render({ ...EMPTY_DRAFT, summary: 'All of it' });
    expect(commit().textContent).toBe('tabs.changes.stageAndCommit {"n":3}');
    await click(commit());
    expect(props.onStageAll).toHaveBeenCalledOnce();
    expect(props.onCommit).not.toHaveBeenCalled();
    expect(summary().value).toBe('All of it');
  });

  it('cannot commit nothing, but can amend only the message', async () => {
    props = { ...props, staged: 0 };
    render({ ...EMPTY_DRAFT, summary: 'Nothing here' });
    expect(commit().disabled).toBe(true);
    await click(option(0));
    expect(commit().disabled).toBe(false);
    expect(props.onLoadHead).not.toHaveBeenCalled(); // a typed message wins
  });

  it('offers the previous message when amending', async () => {
    render();
    await click(option(0));
    await settle();
    expect(draft).toMatchObject({ summary: 'Previous subject', description: 'Previous body', amend: true });
  });

  it('has the AI describe exactly what the commit button would commit', async () => {
    render();
    await click(write());
    await click(option(0));
    await click(write());
    host.dispose();
    host = createHost();
    props = { ...props, staged: 0, unstaged: 2 };
    render();
    await click(write());
    expect(vi.mocked(props.onWrite).mock.calls).toEqual([['staged'], ['amend'], ['all']]);
    expect(props.onCommit).not.toHaveBeenCalled();
  });

  it('has nothing to write about without changes', () => {
    props = { ...props, staged: 0 };
    render();
    expect(write().disabled).toBe(true);
  });

  it('can be stopped while writing, and undone afterwards', async () => {
    props = { ...props, writing: true, canUndo: true };
    render();
    expect(document.querySelectorAll('#commit-head button')).toHaveLength(1);
    await click(write());
    expect(props.onStopWriting).toHaveBeenCalledOnce();
    props = { ...props, writing: false };
    render({ ...EMPTY_DRAFT });
    await click($('#commit-head button'));
    expect(props.onUndoWriting).toHaveBeenCalledOnce();
  });

  it('leads to the AI settings when no provider is set up', async () => {
    props = { ...props, ai: null, staged: 0 };
    render();
    await click(write());
    expect(props.onSetUpAi).toHaveBeenCalledOnce();
  });
});

it('splits a message the way git does', () => {
  expect(splitMessage('One line\n')).toEqual({ summary: 'One line', description: '' });
  expect(joinMessage({ summary: ' A ', description: 'B\n' })).toBe('A\n\nB');
  expect(splitMessage('Subject\n\nBody\n\nMore\n')).toEqual({ summary: 'Subject', description: 'Body\n\nMore' });
});
