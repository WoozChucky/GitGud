import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount, unmount } from '../../mount';
import { CommitFileList, type CommitFileListProps } from './CommitFileList';

let container: HTMLDivElement;
let props: CommitFileListProps;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement('div');
  document.body.appendChild(container);
  props = {
    files: ['src/a.ts', 'readme.md', 'src/nested/b.ts'],
    statuses: [{ path: 'src/a.ts', status: 'A' }, { path: 'src/nested/b.ts', status: 'D' }],
    selectedFile: null,
    viewMode: 'path',
    collapsed: new Set(),
    onSelect: vi.fn(),
    onToggleFolder: vi.fn(),
  };
});
afterEach(() => { act(() => unmount(container)); container.remove(); });

function render() { act(() => mount(container, <CommitFileList {...props}/>)); }
function click(element: Element) { act(() => element.dispatchEvent(new MouseEvent('click', { bubbles: true }))); }

describe('commit file list', () => {
  it('renders statuses and invokes selection on click, Enter, and Space', () => {
    render();
    const rows = container.querySelectorAll<HTMLElement>('.detail-file-row');
    expect(rows).toHaveLength(3);
    expect(rows[0].querySelector('.detail-glyph')?.textContent).toBe('A');
    expect(rows[1].querySelector('.detail-glyph')?.textContent).toBe('M');
    expect(rows[0].querySelector('.change-path')?.getAttribute('title')).toBe('src/a.ts');
    click(rows[0]);
    for (const key of ['Enter', ' ']) act(() => rows[0].dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })));
    expect(props.onSelect).toHaveBeenCalledTimes(3);
    expect(props.onSelect).toHaveBeenCalledWith('src/a.ts');
  });

  it('updates selection and clears/reuses the React root when commits change', () => {
    render();
    props.selectedFile = 'src/a.ts';
    render();
    expect(container.querySelector('.selected')?.getAttribute('data-file')).toBe('src/a.ts');
    act(() => unmount(container));
    expect(container.children).toHaveLength(0);
    props.files = ['next.txt'];
    props.selectedFile = null;
    render();
    expect(container.querySelector('.detail-file-row')?.getAttribute('data-file')).toBe('next.txt');
    expect(container.querySelector('.selected')).toBeNull();
  });

  it('renders sorted tree folders with counts and shares collapsed state', () => {
    props.viewMode = 'tree';
    props.onToggleFolder = path => {
      if (props.collapsed.has(path)) props.collapsed.delete(path);
      else props.collapsed.add(path);
      mount(container, <CommitFileList {...props}/>);
    };
    render();
    const folder = container.querySelector('.tree-folder')!;
    expect(folder.querySelector('.tree-folder-name')?.textContent).toBe('src/');
    expect(folder.querySelector('.tree-count')?.textContent).toBe('2');
    expect(container.querySelectorAll('.detail-file-row')).toHaveLength(3);
    click(folder);
    expect(props.collapsed.has('src')).toBe(true);
    expect(container.querySelectorAll('.detail-file-row')).toHaveLength(1);
    click(container.querySelector('.tree-folder')!);
    expect(container.querySelectorAll('.detail-file-row')).toHaveLength(3);
  });
});
