import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ConflictFile } from '../../app/types';
import { mount } from '../../mount';
import { ConflictResolver, type ConflictResolverProps } from './ConflictResolver';

let container: HTMLDivElement;
let props: ConflictResolverProps;
const file: ConflictFile = { xy: 'UU', path: 'src/a.ts', stages: { base: '1', ours: '2', theirs: '3' }, worktree: '<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs', binary: false, has_markers: true, has_ours: true, has_theirs: true };
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement('div'); document.body.appendChild(container);
  props = {
    files: [],
    labels: { conflicts: 'Conflicts', conflictsHint: 'Resolve each file', kind: xy => `Kind ${xy}`, openInTool: 'Tool', openInToolTitle: 'Open merge tool', stage: 'Stage', stageResolvedTitle: 'Stage resolved', ours: 'Ours', oursTitle: 'Accept ours', theirs: 'Theirs', theirsTitle: 'Accept theirs', manualEdit: 'Edit', manualEditTitle: 'Manual edit', delete: 'Delete', deleteTitle: 'Delete conflict', cancel: 'Cancel', save: 'Save', editTitle: path => `Resolve ${path}`, editHint: 'Merge manually' },
    onResolve: vi.fn().mockResolvedValue(true), onOpenTool: vi.fn(),
  };
});
afterEach(() => container.remove());
function render() { act(() => mount(container, <ConflictResolver {...props}/>)); }

describe('conflict resolver', () => {
  it('is hidden with no conflicts', () => { render(); expect(container.querySelector('#conflicts-panel')).toBeNull(); });
  it('renders conflict row and action availability', () => {
    props.files = [file]; render();
    expect(container.querySelector('.conflict-path')?.textContent).toBe('src/a.ts');
    const buttons = [...container.querySelectorAll<HTMLButtonElement>('.conflict-actions button')];
    expect(buttons[1].disabled).toBe(true);
    expect(buttons[2].disabled).toBe(false);
  });
  it('opens manual editor and saves content', async () => {
    props.files = [file]; render();
    await act(async () => container.querySelectorAll<HTMLButtonElement>('.conflict-actions button')[4].click());
    expect(container.querySelector('#conflict-edit-title')?.textContent).toBe('Resolve src/a.ts');
    const textarea = container.querySelector<HTMLTextAreaElement>('#conflict-edit-input')!;
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(textarea, 'resolved');
      textarea.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await act(async () => container.querySelector('#conflict-edit-save')!.dispatchEvent(new MouseEvent('click', { bubbles: true })));
    expect(props.onResolve).toHaveBeenCalledWith(file, 'manual', 'resolved');
    expect(container.querySelector('#conflict-edit-overlay')).toBeNull();
  });
  it('keeps the merged text open when saving fails', async () => {
    vi.mocked(props.onResolve).mockResolvedValue(false);
    props.files = [file]; render();
    await act(async () => container.querySelectorAll<HTMLButtonElement>('.conflict-actions button')[4].click());
    const textarea = container.querySelector<HTMLTextAreaElement>('#conflict-edit-input')!;
    expect(document.activeElement).toBe(textarea);
    await act(async () => { textarea.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Enter', ctrlKey: true })); });
    expect(props.onResolve).toHaveBeenCalledTimes(1);
    expect(container.querySelector<HTMLTextAreaElement>('#conflict-edit-input')!.value).toBe(file.worktree);
    act(() => { textarea.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Escape' })); });
    expect(container.querySelector('#conflict-edit-overlay')).toBeNull();
  });
  it('says why a file cannot be read, and keeps the others', () => {
    const locked = { ...file, path: 'locked.ts', worktree: null, has_markers: false, error: 'locked.ts: in use' };
    props.files = [locked, file]; render();
    const rows = container.querySelectorAll('.conflict-row');
    expect(rows[0].querySelector('.conflict-error')?.textContent).toBe('locked.ts: in use');
    const can = (row: Element) => [...row.querySelectorAll('button')].map(button => !button.disabled);
    expect(can(rows[0])).toEqual([true, false, true, true, false, true]);
    expect(rows[1].querySelector('.conflict-error')).toBeNull();
    expect(can(rows[1])).toEqual([true, false, true, true, true, true]);
  });
  it('wires tool, ours, theirs and delete actions', async () => {
    props.files = [file]; render();
    const buttons = container.querySelectorAll<HTMLButtonElement>('.conflict-actions button');
    await act(async () => buttons[0].click());
    await act(async () => buttons[2].click());
    await act(async () => buttons[3].click());
    await act(async () => buttons[5].click());
    expect(props.onOpenTool).toHaveBeenCalledWith(file);
    expect(props.onResolve).toHaveBeenCalledWith(file, 'ours');
    expect(props.onResolve).toHaveBeenCalledWith(file, 'theirs');
    expect(props.onResolve).toHaveBeenCalledWith(file, 'delete');
  });
});
