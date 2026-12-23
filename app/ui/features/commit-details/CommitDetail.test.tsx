import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../../mount';
import { CommitDetail, type CommitDetailProps } from './CommitDetail';

let container: HTMLDivElement;
let props: CommitDetailProps;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement('div');
  document.body.appendChild(container);
  props = {
    row: { oid: '123456789', author_name: 'Nuno', parents: ['abcdefghi'] },
    message: 'A subject\n\nA body', counts: '1 added', avatarUrl: null, authored: 'authored today',
    statuses: [{ path: 'src/file.ts', status: 'A' }], files: ['src/file.ts'],
    selectedFile: null, viewMode: 'path', collapsed: new Set(),
    toggle: <button id="toggle"/>,
    onSelect: vi.fn(), onToggleFolder: vi.fn(), onParent: vi.fn(),
  };
});
afterEach(() => container.remove());
function render() { act(() => mount(container, <CommitDetail {...props}/>)); }
function click(element: Element) { act(() => element.dispatchEvent(new MouseEvent('click', { bubbles: true }))); }

describe('commit detail', () => {
  it('renders message, author, parents and file actions', () => {
    render();
    expect(container.querySelector('.detail-subject')?.textContent).toBe('A subject');
    expect(container.querySelector('.detail-body')?.textContent).toBe('A body');
    expect(container.querySelector('.detail-avatar.initials')?.textContent).toBe('N');
    expect(container.querySelector('.detail-author-name')?.textContent).toBe('Nuno');
    expect(container.querySelector('#rp-detail-counts')?.textContent).toBe('1 added');
    click(container.querySelector('.parent-link')!);
    expect(props.onParent).toHaveBeenCalledWith('abcdefghi');
    click(container.querySelector('.detail-file-row')!);
    expect(props.onSelect).toHaveBeenCalledWith('src/file.ts');
    expect(container.querySelector('#rp-detail-files-head #toggle')).not.toBeNull();
  });

  it('shows the author picture and folders', () => {
    props.avatarUrl = 'https://example.invalid/avatar.png';
    props.viewMode = 'tree';
    render();
    expect(container.querySelector('.detail-avatar img')?.getAttribute('src')).toBe('https://example.invalid/avatar.png');
    expect(container.querySelector('.tree-folder-name')?.textContent).toBe('src/');
  });
});
