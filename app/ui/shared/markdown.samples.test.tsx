import { act } from 'react';
import { afterEach, beforeEach, expect, it } from 'vitest';
import { mount } from '../mount';
import { createHost } from '../test-utils';
import { Markdown } from './Markdown';
import samples from '../../../crates/gud-markdown/tests/samples/samples.json';

/** What the native interface has to show for the same text, see
 * crates/gud-markdown/tests/samples.rs. After a wanted change, write the file
 * anew with: npx vitest run markdown.samples -u */
const RESULTS = '../../../crates/gud-markdown/tests/samples/web.json';

type Inline = string | [string, ...unknown[]];
type Block = [string, ...unknown[]];
const MARKS: Record<string, string> = { STRONG: 'strong', EM: 'emphasis', DEL: 'strike' };

function inlines(nodes: Node[]): Inline[] {
  return nodes.flatMap((node): Inline[] => {
    if (node instanceof Text) return [node.data];
    const element = node as Element, inner = () => inlines([...element.childNodes]);
    if (element.tagName === 'BR') return [['break']];
    if (element.tagName === 'CODE') return [['code', element.textContent!]];
    if (element.matches('button.md-link')) return [['link', element.getAttribute('title'), inner()]];
    if (element.tagName in MARKS) return [[MARKS[element.tagName], inner()]];
    throw new Error('unexpected element ' + element.outerHTML);
  });
}

/** Joins texts and blanks the way a browser does when it lays out a line, and
 * leaves out what then has nothing to show. */
function line(nodes: Node[]): Inline[] {
  let blank = true;
  let last: { text: string } | undefined;
  type Leaf = { text: string; wrap: (text: string) => Inline };
  type Tree = Leaf | { kind: [string, ...unknown[]]; inner: Tree[] } | null;
  const trim = () => { if (last?.text.endsWith(' ')) last.text = last.text.slice(0, -1); last = undefined; blank = true; };
  const read = (parts: Inline[]): Tree[] => parts.map(part => {
    if (Array.isArray(part) && part[0] === 'break') { trim(); return null; }
    if (Array.isArray(part) && part[0] !== 'code') return { kind: part.slice(0, -1) as [string, ...unknown[]], inner: read(part.at(-1) as Inline[]) };
    let text = (typeof part === 'string' ? part : part[1] as string).replace(/[ \t\n\r\f]+/g, ' ');
    if (blank && text.startsWith(' ')) text = text.slice(1);
    const leaf: Leaf = { text, wrap: typeof part === 'string' ? text => text : text => ['code', text] };
    if (text) { blank = text.endsWith(' '); last = leaf; }
    return leaf;
  });
  const write = (trees: Tree[]): Inline[] => trees.reduce<Inline[]>((done, tree) => {
    if (!tree) return [...done, ['break']];
    if ('inner' in tree) { const inner = write(tree.inner); return inner.length ? [...done, [...tree.kind, inner]] : done; }
    const next = tree.wrap(tree.text), before = done.at(-1);
    if (!tree.text) return done;
    return typeof next === 'string' && typeof before === 'string' ? [...done.slice(0, -1), before + next] : [...done, next];
  }, []);
  const trees = read(inlines(nodes));
  trim();
  return write(trees);
}

function blocks(parent: Element): Block[] {
  const found: Block[] = [];
  let loose: Node[] = [];
  const add = (kind: string, nodes: Node[]) => { const content = line(nodes); if (content.length) found.push([kind, content]); };
  const flush = () => { add('paragraph', loose); loose = []; };
  for (const node of parent.childNodes) {
    const element = node as Element;
    if (!/^(?:H4|P|PRE|BLOCKQUOTE|UL|OL|HR|DIV)$/.test(element.tagName ?? '')) { loose.push(node); continue; }
    flush();
    switch (element.tagName) {
      case 'H4': add('heading', [...element.childNodes]); break;
      case 'P': add('paragraph', [...element.childNodes]); break;
      // A line break at the very end shows no other line.
      case 'PRE': found.push(['code', element.textContent!.replace(/\n$/, '')]); break;
      case 'BLOCKQUOTE': found.push(['quote', blocks(element)]); break;
      case 'HR': found.push(['rule']); break;
      case 'DIV': {
        const row = (tr: Element) => [...tr.children].map(cell => line([...cell.childNodes]));
        found.push(['table', row(element.querySelector('thead tr')!), [...element.querySelectorAll('tbody tr')].map(row)]);
        break;
      }
      default: {
        const tight = ![...element.children].some(item => [...item.children].some(child => child.tagName === 'P'));
        found.push(['list', element.tagName === 'OL' ? Number(element.getAttribute('start')) : null, tight ? 'tight' : 'loose', [...element.children].map(blocks)]);
      }
    }
  }
  flush();
  return found;
}

/** JSON in which characters that nobody can see are written by number. */
const json = (value: unknown) => JSON.stringify(value)
  .replace(/[\u007f-\u00a0\u2028-\u202f\ufeff]/g, unseen => '\\u' + unseen.charCodeAt(0).toString(16).padStart(4, '0'));

let host: ReturnType<typeof createHost>;
beforeEach(() => { host = createHost(); });
afterEach(() => host.dispose());

function show(text: string, breaks: boolean): Block[] {
  act(() => mount(host.host, <Markdown text={text} onLink={() => {}} breaks={breaks}/>));
  return blocks(host.host.querySelector('.md')!);
}

it('shows every sample as written down for the native interface', async () => {
  const results = Object.entries(samples).map(([name, text]) => {
    const kept = json(show(text, true)), joined = json(show(text, false));
    return `  ${JSON.stringify(name)}: {\n    "kept": ${kept}${joined === kept ? '' : `,\n    "joined": ${joined}`}\n  }`;
  });
  await expect(`{\n${results.join(',\n')}\n}\n`).toMatchFileSnapshot(RESULTS);
});
