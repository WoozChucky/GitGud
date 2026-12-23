import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { ReflogModal, type ReflogModalProps } from './ReflogModal';

let container: HTMLDivElement;
let props: ReflogModalProps;
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement('div'); document.body.appendChild(container);
  props = {
    open: true, refs: ['main', 'feature'], selectedRef: '',
    entries: [{ oid: 'abcdef1234567890', selector: 'HEAD@{0}', subject: 'commit: test', date: 'today' }],
    diff: null, loadingDiff: false,
    labels: { title: 'Reflog', selectTitle: 'Select ref', close: 'Close', hint: 'Hint', none: 'No entries', loading: 'Loading', noDiff: 'No diff' },
    onClose: vi.fn(), onRefChange: vi.fn(), onSelectEntry: vi.fn(),
  };
});
afterEach(() => container.remove());
function render() { act(() => mount(container, <ReflogModal {...props}/>)); }

describe('reflog modal', () => {
  it('renders entries and routes ref, entry and close actions', async () => {
    render();
    expect(container.querySelector('.reflog-selector')?.textContent).toBe('HEAD@{0}');
    expect(container.querySelector('.reflog-oid')?.textContent).toBe('abcdef1');
    await act(async () => {
      const select = container.querySelector<HTMLSelectElement>('#reflog-ref')!;
      select.value = 'feature'; select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    expect(props.onRefChange).toHaveBeenCalledWith('feature');
    await act(async () => { container.querySelector('.reflog-row')!.dispatchEvent(new MouseEvent('click', { bubbles: true })); });
    expect(props.onSelectEntry).toHaveBeenCalledWith(props.entries![0]);
    expect(container.querySelector('.reflog-row')?.classList.contains('selected')).toBe(true);
    await act(async () => { container.querySelector('#reflog-close')!.dispatchEvent(new MouseEvent('click', { bubbles: true })); });
    expect(props.onClose).toHaveBeenCalledOnce();
  });
  it('shows loading, diff, no-diff and empty states', () => {
    props.loadingDiff = true; render();
    expect(container.querySelector('#reflog-diff')?.textContent).toBe('Loading');
    props.loadingDiff = false; props.diff = 'diff content'; render();
    expect(container.querySelector('#reflog-diff')?.textContent).toBe('diff content');
    props.diff = ''; render();
    expect(container.querySelector('#reflog-diff')?.textContent).toBe('No diff');
    props.entries = []; props.diff = null; render();
    expect(container.querySelector('#reflog-list')?.textContent).toContain('No entries');
  });
  it('closes on Escape and stays mounted when closed', async () => {
    render();
    await act(async () => { container.querySelector('#reflog-overlay')!.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, key: 'Escape' })); });
    expect(props.onClose).toHaveBeenCalledOnce();
    props.open = false; render();
    expect(container.querySelector('#reflog-overlay')).toBeNull();
  });
});
