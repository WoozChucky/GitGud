import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { $, click, createHost, press, t, texts } from '../../test-utils';
import { ChangesList, type ChangesListProps } from './ChangesList';

let host: ReturnType<typeof createHost>;
let props: ChangesListProps;
const both = { path: 'src/both.ts', kind: 'modified', label: 'MM', xy: 'MM' };
const added = { path: 'src/new.ts', kind: 'untracked', label: '+', xy: '??' };
const conflict = { path: 'src/fight.ts', kind: 'conflicted', label: '!', xy: 'UU' };

beforeEach(() => {
  host = createHost();
  props = {
    unstaged: [added, both], staged: [both], viewMode: 'path', collapsed: new Set(), selected: null, t,
    onSelect: vi.fn(), onStage: vi.fn(), onUnstage: vi.fn(), onDiscard: vi.fn(), onContext: vi.fn(), onToggleFolder: vi.fn(),
  };
});
afterEach(() => host.dispose());
const render = () => act(() => mount(host.host, <ChangesList {...props}/>));
const rows = () => [...document.querySelectorAll<HTMLElement>('.change-row:not(.tree-folder)')];
const button = (row: Element, label: string) => row.querySelector(`[aria-label="${label}"]`);

describe('working changes list', () => {
  it('opens a file by click and Enter, and moves it with Space', async () => {
    render();
    expect(rows().map(row => row.querySelector('.state')!.textContent)).toEqual(['+', 'M', 'M']);
    await click(rows()[0]);
    await press(rows()[1], 'Enter');
    expect(vi.mocked(props.onSelect).mock.calls).toEqual([[added, 'unstaged'], [both, 'unstaged']]);
    await press(rows()[0], ' ');
    await press(rows()[2], ' ');
    expect(props.onStage).toHaveBeenCalledWith(['src/new.ts']);
    expect(props.onUnstage).toHaveBeenCalledWith(['src/both.ts']);
    await press(rows()[0], 'ArrowDown');
    expect(document.activeElement).toBe(rows()[1]);
  });

  it('runs row and section actions without opening the file', async () => {
    render();
    await click(button(rows()[0], 'tabs.changes.stage')!);
    await click(button(rows()[0], 'menu.discardFile')!);
    await click(button(rows()[2], 'tabs.changes.unstage')!);
    expect(button(rows()[2], 'menu.discardFile')).toBeNull();
    for (const section of document.querySelectorAll('.stage-all-btn')) await click(section);
    expect(vi.mocked(props.onStage).mock.calls).toEqual([[['src/new.ts']], [['src/new.ts', 'src/both.ts']]]);
    expect(vi.mocked(props.onDiscard).mock.calls).toEqual([[[added]], [[added, both]]]);
    expect(vi.mocked(props.onUnstage).mock.calls).toEqual([[['src/both.ts']], [['src/both.ts']]]);
    expect(props.onSelect).not.toHaveBeenCalled();
  });

  it('never stages or discards a conflict in bulk', async () => {
    props.unstaged = [conflict, added];
    render();
    expect(rows()[0].querySelectorAll('.row-actions button')).toHaveLength(0);
    for (const section of document.querySelectorAll('section:first-child .stage-all-btn')) await click(section);
    expect(props.onStage).toHaveBeenCalledWith(['src/new.ts']);
    expect(props.onDiscard).toHaveBeenCalledWith([added]);
  });

  it('marks the open side only of a file that is on both', () => {
    props.selected = { path: 'src/both.ts', side: 'staged' };
    render();
    expect([...document.querySelectorAll<HTMLElement>('.selected')].map(row => row.dataset.side)).toEqual(['staged']);
  });

  it('collapses a folder on both sides, and says when there is nothing', async () => {
    props.viewMode = 'tree';
    render();
    expect(document.querySelectorAll('.tree-folder')).toHaveLength(2);
    await click($('.tree-folder'));
    expect(props.onToggleFolder).toHaveBeenCalledWith('src');
    props.collapsed = new Set(['src']);
    render();
    expect(rows()).toHaveLength(0);
    props.unstaged = [];
    props.staged = [];
    render();
    expect(texts('.empty-state-title')).toEqual(['empty.changesTitle']);
  });
});
