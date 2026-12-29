import { act } from 'react';
import { afterEach, expect, it } from 'vitest';
import { mount } from '../../mount';
import { createHost, fakeShell, settle, t, texts } from '../../test-utils';
import { ImageView, isImage } from './ImageView';

let dispose = () => {};
afterEach(() => dispose());

async function show(sides: { old: string | null; new: string | null }, mode: 'diff' | 'file' = 'diff') {
  const made = createHost();
  dispose = made.dispose;
  const shell = fakeShell({ repo_image_sides: () => sides });
  act(() => mount(made.host, <ImageView invoke={shell.invoke} path="C:/repo" target="commit:abc" file="img/logo.PNG" mode={mode} t={t}/>));
  await settle();
  return shell;
}

it('knows pictures by their extension', () => {
  expect(['a.png', 'b/c.JPG', 'd.jpeg', 'e.gif', 'f.webp', 'g.bmp', 'h.ico'].every(isImage)).toBe(true);
  expect(['a.svg', 'png', 'a.png.txt', '.png', 'folder.png/readme'].some(isImage)).toBe(false);
});

it('shows a changed picture before and after', async () => {
  const shell = await show({ old: 'AAAA', new: 'AAE=' });
  expect(shell.invoke).toHaveBeenCalledWith('repo_image_sides', { path: 'C:/repo', target: 'commit:abc', file: 'img/logo.PNG' });
  expect(texts('figcaption')).toEqual(['diffSurface.imageBefore3 B', 'diffSurface.imageAfter2 B']);
  expect([...document.querySelectorAll('img')].map(img => img.getAttribute('src'))).toEqual(['data:image/png;base64,AAAA', 'data:image/png;base64,AAE=']);
});

it('names an added or a deleted picture', async () => {
  await show({ old: null, new: 'AAAA' });
  expect(texts('figcaption')).toEqual(['diffSurface.imageAdded3 B']);
  dispose();
  await show({ old: 'AAAA', new: null });
  expect(texts('figcaption')).toEqual(['diffSurface.imageDeleted3 B']);
});

it('shows only the picture as it is now in the file view, and says when there is none', async () => {
  await show({ old: 'AAAA', new: 'AAE=' }, 'file');
  expect(texts('figcaption')).toEqual(['diffSurface.fileView2 B']);
  dispose();
  await show({ old: 'AAAA', new: null }, 'file');
  expect(texts('.surface-message')).toEqual(['diffSurface.imageMissing']);
});
