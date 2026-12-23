import { describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { Code } from './Code';
import { cut } from './highlight';

const rendered = (html: string) => { const node = document.createElement('div'); node.innerHTML = html; return node; };

describe('highlighting', () => {
  it('takes the colours from Monaco and the text from the file', () => {
    const line = '\tlet a = "<b>";';
    const pieces = cut(line, rendered('<span><span class="mtk1">\u00a0</span><span class="mtk6">let</span><span class="mtk1">\u00a0a\u00a0=\u00a0</span><span class="mtk5">"&lt;b&gt;"</span><span class="mtk1">;</span></span>'))!;
    expect(pieces.map(piece => piece.text)).toEqual(['\t', 'let', ' a = ', '"<b>"', ';']);
    expect(pieces[3].className).toBe('mtk5');
    expect(renderToStaticMarkup(<Code text={line} pieces={pieces}/>)).toContain('&lt;b&gt;');
  });
  it('falls back to plain text when the lengths or the line differ', () => {
    expect(cut('abc', rendered('<span><span class="mtk1">ab</span></span>'))).toBeNull();
    expect(renderToStaticMarkup(<Code text="new" pieces={[{ text: 'old', className: 'mtk1' }]}/>)).toBe('new');
  });
});
