import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount, unmount } from '../../mount';
import { ChangesDiff, type ChangesDiffProps } from './ChangesDiff';

let container: HTMLDivElement;
let props: ChangesDiffProps;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement('div');
  document.body.appendChild(container);
  props = {
    untracked: false, untrackedHint: 'Whole file only',
    binaryHint: 'Binary', emptyHint: '(no diff)', actionLabel: 'Stage hunk', onHunk: vi.fn().mockResolvedValue(undefined),
    view: { binary: false, hunks: [{ header: '@@ -5,2 +5,2 @@', lines: [' context', '-old', '+new', '\\ No newline at end of file'] }] },
  };
});
afterEach(() => { act(() => unmount(container)); container.remove(); });
function render() { act(() => mount(container, <ChangesDiff {...props}/>)); }

describe('working changes diff', () => {
  it('renders correct old/new line numbers and dispatches the selected hunk', async () => {
    render();
    const rows = container.querySelectorAll('.dl');
    expect(rows).toHaveLength(4);
    expect([...rows[0].querySelectorAll('.dl-num')].map(e => e.textContent)).toEqual(['5', '5']);
    expect([...rows[1].querySelectorAll('.dl-num')].map(e => e.textContent)).toEqual(['6', '']);
    expect([...rows[2].querySelectorAll('.dl-num')].map(e => e.textContent)).toEqual(['', '6']);
    expect([...rows[3].querySelectorAll('.dl-num')].map(e => e.textContent)).toEqual(['', '']);
    await act(async () => container.querySelector<HTMLButtonElement>('.hunk-head button')!.click());
    expect(props.onHunk).toHaveBeenCalledWith(0, props.view.hunks[0]);
  });

  it('colours each line from its own side of the file', () => {
    const line = (text: string, className: string) => [{ text, className }];
    props.before = [[], [], [], [], line('context', 'old5'), line('old', 'old6')];
    props.after = [[], [], [], [], line('context', 'new5'), line('changed since', 'new6')];
    render();
    expect([...container.querySelectorAll('.dl-text')].map(node => node.textContent)).toEqual([' context', '-old', '+new', '\\ No newline at end of file']);
    // The last one belongs to a newer version of the file: no colour rather than a wrong text.
    expect([...container.querySelectorAll('.dl-text > span:not(.dl-sign)')].map(node => node.className)).toEqual(['new5', 'old6']);
  });

  it('disables the hunk action until the operation completes', async () => {
    let complete!: () => void;
    props.onHunk = vi.fn(() => new Promise<void>(resolve => { complete = resolve; }));
    render();
    const button = container.querySelector<HTMLButtonElement>('.hunk-head button')!;
    act(() => button.click());
    expect(button.disabled).toBe(true);
    await act(async () => complete());
    expect(button.disabled).toBe(false);
  });

  it('shows untracked, binary and empty states', () => {
    props.untracked = true;
    render();
    expect(container.querySelector('.hint')?.textContent).toBe('Whole file only');
    expect(container.querySelector('.hunk-head button')).toBeNull();
    props.view = { binary: true, hunks: [] };
    render();
    expect(container.textContent).toContain('Binary');
    props.view = { binary: false, hunks: [] };
    render();
    expect(container.textContent).toContain('(no diff)');
  });
});
