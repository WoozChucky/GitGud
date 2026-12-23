import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '../mount';
import { $, click, createHost, texts } from '../test-utils';
import { Markdown } from './Markdown';

let host: ReturnType<typeof createHost>;
const onLink = vi.fn();
const show = (text: string) => act(() => mount(host.host, <Markdown text={text} onLink={onLink}/>));

beforeEach(() => { host = createHost(); onLink.mockClear(); });
afterEach(() => host.dispose());

describe('Markdown', () => {
  it('turns headings, bold-only lines, emphasis, code and lists into structure', () => {
    show('**What it does**\n\nAdds *one* `window_state` module.\n\n### Risks\n\n- **DPI** is not handled\n- second\n  - nested `Mutex<Option<State>>`\n\n3. third');
    expect(texts('h4')).toEqual(['What it does', 'Risks']);
    expect(texts('p')).toEqual(['Adds one window_state module.']);
    expect(texts('code')).toEqual(['window_state', 'Mutex<Option<State>>']);
    expect(texts('.md > ul > li > ul > li')).toEqual(['nested Mutex<Option<State>>']);
    expect($('ol').getAttribute('start')).toBe('3');
    expect($('.md').textContent).not.toContain('*');
  });

  it('keeps a sentence that merely starts bold as text', () => {
    show('**Note** this is a sentence.');
    expect($('h4')).toBeNull();
    expect($('strong').textContent).toBe('Note');
  });

  it('shows code blocks and tables, and unwraps an answer fenced as a whole', () => {
    show('```rust\nlet a = "**x**";\n```\n\n| a | b |\n|---|---|\n| 1 | `2` |');
    expect($('pre code').textContent).toBe('let a = "**x**";');
    expect(texts('td')).toEqual(['1', '2']);
    show('```markdown\n### Title\n\ntext\n```');
    expect([texts('h4'), $('pre')]).toEqual([['Title'], null]);
  });

  it('reads the HTML people put into issues', async () => {
    show('<!-- Fill in\n\nthis -->\n<details><summary>Log</summary>\n\n`x`\n</details>\n\n<p align="center"><img width="3" alt="shot" src="https://x.test/a.png"></p>\n\none <b>two</b> <foo>\n\n[![badge](https://x.test/b.svg)](https://x.test/ci)');
    expect($('.md').textContent).toBe('Logxshotone two <foo>badge');
    expect(texts('.md-link')).toEqual(['shot', 'badge']);
    await click($('.md-link'));
    expect(onLink).toHaveBeenLastCalledWith('https://x.test/a.png');
    expect(host.host.querySelector('img, button button')).toBeNull();
  });

  it('keeps single line breaks when asked to', () => {
    act(() => mount(host.host, <Markdown text={'a\nb'} onLink={onLink} breaks/>));
    expect(host.host.querySelectorAll('.md br')).toHaveLength(1);
  });

  it('never creates elements from HTML, loads pictures or follows odd links', async () => {
    show('<img src=x onerror=alert(1)> <script>alert(1)</script>\n\n![diagram](https://x.test/a.png) [bad](javascript:alert(1)) [good](https://x.test/)');
    expect(host.host.querySelector('img, script, a')).toBeNull();
    expect($('.md').textContent).toContain('<img src=x');
    expect(texts('.md-link')).toEqual(['diagram', 'good']);
    await click(document.querySelectorAll('.md-link')[1]);
    expect(onLink).toHaveBeenCalledExactlyOnceWith('https://x.test/');
  });
});
