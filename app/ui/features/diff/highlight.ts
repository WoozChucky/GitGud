import { useEffect, useState } from 'react';
import { languageFor, loadMonaco } from './monaco';

/** A stretch of one line in one colour; the classes come from Monaco's theme. */
export type Piece = { text: string; className: string };
/** By line, in file order. */
export type Highlighted = Piece[][];

/** Colouring takes longer than reading a file this big is worth. */
const MAX_LENGTH = 500_000;

/** Cuts `line` where Monaco's rendering of it changes colour. The text itself is
 * ours: Monaco's has other blanks in it, and nothing of its HTML gets shown. */
export function cut(line: string, rendered: Element): Piece[] | null {
  const pieces: Piece[] = [];
  let at = 0;
  for (const span of rendered.querySelectorAll('span[class^="mtk"]')) {
    const end = at + span.textContent!.length;
    pieces.push({ text: line.slice(at, end), className: span.className });
    at = end;
  }
  return at === line.length ? pieces : null;
}

async function highlight(text: string, file: string): Promise<Highlighted | null> {
  if (!text || text.length > MAX_LENGTH) return null;
  const monaco = await loadMonaco();
  const language = languageFor(monaco, file);
  if (language === 'plaintext') return null;
  const lines = text.split(/\r?\n/);
  // One character per tab, so that lengths match the original.
  const html = await monaco.editor.colorize(lines.join('\n').replace(/\t/g, ' '), language, {});
  const page = new DOMParser().parseFromString(html, 'text/html');
  const rendered = html.split(/<br\s*\/?>/).map(part => {
    const holder = page.createElement('div');
    holder.innerHTML = part; // of an inert document
    return holder;
  });
  return lines.map((line, index) => (rendered[index] && cut(line, rendered[index])) ?? [{ text: line, className: '' }]);
}

/** null until the colours are known, and for files without any. */
export function useHighlight(text: string | undefined, file: string): Highlighted | null {
  const [result, setResult] = useState<{ text: string; file: string; lines: Highlighted | null } | null>(null);
  useEffect(() => {
    if (!text) return;
    let live = true;
    // Plain text is still readable when the colours cannot be loaded.
    highlight(text, file).catch(() => null).then(lines => { if (live) setResult({ text, file, lines }); });
    return () => { live = false; };
  }, [text, file]);
  return result && result.text === text && result.file === file ? result.lines : null;
}
